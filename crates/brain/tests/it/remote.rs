//! `brain remote`: served on this computer alone, to the public address the person's own tunnel
//! carries, and stopped by `brain remote off`.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use reqwest::blocking::{Client, Response};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::Home;

const PUBLIC: &str = "https://brain.example";
pub(crate) const CALLBACK: &str = "https://claude.ai/api/mcp/auth_callback";
pub(crate) const VERIFIER: &str = "a-verifier-of-forty-three-or-more-characters.~_";

/// A `brain remote on` running in the background, and what it printed.
pub(crate) struct Serving {
    pub(crate) child: Child,
    lines: mpsc::Receiver<String>,
    pub(crate) said: Vec<String>,
    pub(crate) port: u16,
    pub(crate) local: String,
    pub(crate) http: Client,
}

impl Serving {
    /// Started with `args` after `remote on --port <a free port>`, waiting for `ready`.
    pub(crate) fn start(h: &Home, args: &[&str], env: &[(&str, &str)], ready: &str) -> Serving {
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        super::seed_models_for_runtime(h.home.path(), env);
        let mut child = h
            .command()
            .args(["remote", "on", "--port", &port.to_string()])
            .args(args)
            .envs(env.iter().copied())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let (to, lines) = mpsc::channel();
        let out = child.stdout.take().unwrap();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if to.send(line).is_err() {
                    break;
                }
            }
        });
        let mut s = Serving {
            child,
            lines,
            said: Vec::new(),
            port,
            local: format!("http://127.0.0.1:{port}"),
            http: Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(30))
                .build()
                .unwrap(),
        };
        s.wait_for(ready);
        s
    }

    /// The first line printed from now on that starts with `start`, without it.
    pub(crate) fn wait_for(&mut self, start: &str) -> String {
        let until = Instant::now() + Duration::from_secs(30);
        loop {
            let left = until.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(line) => {
                    self.said.push(line.clone());
                    if let Some(rest) = line.strip_prefix(start) {
                        return rest.to_string();
                    }
                }
                Err(_) => {
                    let _ = self.child.kill();
                    let err = self.stderr();
                    panic!("no {start:?} in {:?}; stderr: {err}", self.said);
                }
            }
        }
    }

    /// What it said on stderr, once it has ended.
    pub(crate) fn stderr(&mut self) -> String {
        let mut err = String::new();
        if let Some(mut e) = self.child.stderr.take() {
            let _ = e.read_to_string(&mut err);
        }
        err
    }

    pub(crate) fn get(&self, path: &str) -> Response {
        self.http
            .get(format!("{}{path}", self.local))
            .send()
            .unwrap()
    }

    /// `raw` sent on a new connection, and what came back before it closed or `wait` passed.
    pub(crate) fn raw(&self, raw: &str, wait: Duration) -> String {
        let mut c = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        c.set_read_timeout(Some(wait)).unwrap();
        // A connection closed unanswered may refuse what is written to it.
        let _ = c.write_all(raw.as_bytes());
        let mut back = Vec::new();
        let _ = c.read_to_end(&mut back);
        String::from_utf8_lossy(&back).into_owned()
    }

    /// The pairing code on the person's screen now.
    pub(crate) fn code(&self) -> String {
        let shown = self.said.iter().rev().find_map(|l| {
            l.strip_prefix("Pairing code to type when it asks: ")
                .or_else(|| l.strip_prefix("Pairing code for the next app: "))
        });
        shown.expect("a pairing code was shown").to_string()
    }

    pub(crate) fn post_form<K: AsRef<str>, V: AsRef<str>>(
        &self,
        path: &str,
        pairs: &[(K, V)],
    ) -> Response {
        let body = form_urlencoded::Serializer::new(String::new())
            .extend_pairs(pairs)
            .finish();
        self.http
            .post(format!("{}{path}", self.local))
            .header("content-type", "application/x-www-form-urlencoded")
            .body(body)
            .send()
            .unwrap()
    }

    pub(crate) fn register(&self, redirect: &str) -> Response {
        self.http
            .post(format!("{}/register", self.local))
            .json(&json!({"client_name": "Claude", "redirect_uris": [redirect]}))
            .send()
            .unwrap()
    }

    /// A registered app's id, sent back to `redirect`.
    pub(crate) fn client(&self, redirect: &str) -> String {
        let r = self.register(redirect);
        assert_eq!(r.status(), 201);
        r.json::<Value>().unwrap()["client_id"]
            .as_str()
            .unwrap()
            .to_string()
    }

    /// An allowed sign-in of `client` with `code`, as the page posts it: the app's code.
    pub(crate) fn allow(&mut self, client: &str, code: &str) -> String {
        let mut allowed = asked(client).to_vec();
        allowed.extend([("pairing_code", code.into()), ("answer", "allow".into())]);
        let r = self.post_form("/authorize", &allowed);
        assert_eq!(r.status(), 303);
        let back = location_query(&r);
        assert_eq!(back["iss"], PUBLIC);
        assert_eq!(back["state"], "the-apps-state");
        self.wait_for("Pairing code for the next app: ");
        back["code"].clone()
    }

    /// Signs in as claude.ai does, typing the code on screen; the access token.
    pub(crate) fn sign_in(&mut self) -> String {
        let client = self.client(CALLBACK);
        let code = self.code();
        let code = self.allow(&client, &code);
        let r = self.post_form(
            "/token",
            &[
                ("grant_type", "authorization_code"),
                ("code", &code),
                ("redirect_uri", CALLBACK),
                ("client_id", &client),
                ("code_verifier", VERIFIER),
                ("resource", &format!("{PUBLIC}/mcp")),
            ],
        );
        assert_eq!(r.status(), 200);
        r.json::<Value>().unwrap()["access_token"]
            .as_str()
            .unwrap()
            .to_string()
    }

    /// One JSON-RPC request to `/mcp` with `token` in protocol `version`, with the headers the
    /// 2026-07-28 transport asks for, which older servers ignore: the status and the reply.
    pub(crate) fn rpc_as(
        &self,
        token: &str,
        version: &str,
        method: &str,
        params: Value,
    ) -> (u16, Value) {
        let mut req = (self.http.post(format!("{}/mcp", self.local)))
            .bearer_auth(token)
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", version)
            .header("mcp-method", method);
        if let Some(name) = params["name"].as_str() {
            req = req.header("mcp-name", name);
        }
        let r = req
            .json(&json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}))
            .send()
            .unwrap();
        let status = r.status().as_u16();
        let text = r.text().unwrap();
        // An event stream carries the reply on its data line.
        let body = text
            .lines()
            .find_map(|l| l.strip_prefix("data: "))
            .unwrap_or(&text);
        (status, serde_json::from_str(body).unwrap_or(json!(text)))
    }

    pub(crate) fn rpc(&self, token: &str, method: &str, params: Value) -> Value {
        let (status, reply) = self.rpc_as(token, "2025-11-25", method, params);
        assert_eq!(status, 200, "{method}: {reply}");
        reply
    }

    /// What a tool call answered, as text.
    pub(crate) fn call(&self, token: &str, tool: &str, args: Value) -> String {
        let r = self.rpc(
            token,
            "tools/call",
            json!({"name": tool, "arguments": args}),
        );
        r["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("{r}"))
            .to_string()
    }

    pub(crate) fn tools(&self, token: &str) -> Vec<String> {
        let hello = json!({
            "protocolVersion": "2025-11-25",
            "capabilities": {},
            "clientInfo": {"name": "test", "version": "1"},
        });
        self.rpc(token, "initialize", hello);
        let listed = self.rpc(token, "tools/list", json!({}));
        let mut names: Vec<String> = (listed["result"]["tools"].as_array())
            .unwrap_or_else(|| panic!("{listed}"))
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect();
        names.sort();
        names
    }

    pub(crate) fn stopped_within(&mut self, wait: Duration) -> bool {
        let until = Instant::now() + wait;
        while Instant::now() < until {
            if self.child.try_wait().unwrap().is_some() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }
}

impl Drop for Serving {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The challenge of `VERIFIER`, as PKCE S256 makes it.
pub(crate) fn challenge() -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(VERIFIER.as_bytes()))
}

/// What an authorization request of `client` carries, as claude.ai sends it.
pub(crate) fn asked(client: &str) -> [(&'static str, String); 7] {
    [
        ("response_type", "code".into()),
        ("client_id", client.into()),
        ("redirect_uri", CALLBACK.into()),
        ("code_challenge", challenge()),
        ("code_challenge_method", "S256".into()),
        ("state", "the-apps-state".into()),
        ("resource", format!("{PUBLIC}/mcp")),
    ]
}

/// Where a redirect to claude.ai's callback sends the app, and with what.
pub(crate) fn location_query(r: &Response) -> std::collections::HashMap<String, String> {
    let at = r.headers()["location"].to_str().unwrap();
    let (to, query) = at.split_once('?').unwrap();
    assert_eq!(to, CALLBACK);
    form_urlencoded::parse(query.as_bytes())
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// A home with one note, which nothing in it reaches before a sign-in.
pub(crate) fn gardened() -> Home {
    super::mcp::indexed(&[(
        "watering.md",
        "---\ndate: 2026-12-01\n---\n# Watering the garden\n\nThe tomato beds are watered on Tuesdays.\n",
    )])
}

const READY: &str = "Stop with Ctrl-C or brain remote off.";

#[test]
fn the_address_says_where_to_sign_in_and_off_stops_it() {
    let h = gardened();
    let mut s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    assert!(
        s.said
            .iter()
            .any(|l| l == "brain is reachable at https://brain.example/mcp"),
        "{:?}",
        s.said
    );
    let resource: Value = s
        .get("/.well-known/oauth-protected-resource/mcp")
        .json()
        .unwrap();
    assert_eq!(resource["resource"], "https://brain.example/mcp");
    assert_eq!(resource["authorization_servers"], json!([PUBLIC]));
    let server: Value = s
        .get("/.well-known/oauth-authorization-server")
        .json()
        .unwrap();
    assert_eq!(server["issuer"], PUBLIC);
    assert_eq!(server["code_challenge_methods_supported"], json!(["S256"]));
    assert_eq!(
        server["token_endpoint_auth_methods_supported"],
        json!(["none"])
    );

    let status = h.run(&["remote", "status"]);
    assert!(status.contains("is reachable remotely"), "{status}");
    let again = h
        .brain()
        .args(["remote", "on", "--url", PUBLIC, "--port", "0"])
        .output()
        .unwrap();
    assert!(!again.status.success());
    assert!(String::from_utf8_lossy(&again.stderr).contains("already reachable"));
    let off = h.run(&["remote", "off"]);
    assert!(off.contains("no longer reachable remotely"), "{off}");
    assert!(s.stopped_within(Duration::from_secs(5)));
    let status = h.run(&["remote", "status"]);
    assert!(status.contains("is not reachable remotely"), "{status}");
}

#[test]
fn nothing_is_served_before_setup() {
    let h = Home::new();
    let out = h
        .brain()
        .args(["remote", "on", "--url", PUBLIC])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("not set up"));
}

/// A page that points a name of its own at this computer, or a browser on another site, reaches
/// nothing, whatever the path.
#[test]
fn another_host_or_origin_is_refused_on_every_path() {
    let h = gardened();
    let s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    let resource = "/.well-known/oauth-protected-resource/mcp";
    for path in [resource, "/mcp", "/elsewhere"] {
        let r = s
            .http
            .get(format!("{}{path}", s.local))
            .header("host", "rebound.example")
            .send()
            .unwrap();
        assert_eq!(r.status(), 403, "{path}");
        assert_eq!(r.text().unwrap(), "host not allowed");
        let r = s
            .http
            .get(format!("{}{path}", s.local))
            .header("origin", "https://elsewhere.example")
            .send()
            .unwrap();
        assert_eq!(r.status(), 403, "{path}");
        assert_eq!(r.text().unwrap(), "origin not allowed");
    }
    // What the metadata names comes from --url, never from the Host a request names.
    let named: Value = (s.http.get(format!(
        "{}/.well-known/oauth-authorization-server",
        s.local
    )))
    .header("host", "localhost")
    .send()
    .unwrap()
    .json()
    .unwrap();
    assert_eq!(named["issuer"], PUBLIC);
    assert_eq!(named["token_endpoint"], format!("{PUBLIC}/token"));
    // The public name, through the tunnel, and its own origin are let through.
    let r = s
        .http
        .get(format!("{}{resource}", s.local))
        .header("host", "Brain.Example")
        .header("origin", PUBLIC)
        .send()
        .unwrap();
    assert_eq!(r.status(), 200);
}

/// The 33rd connection is closed unanswered, and a body that stalls is cut off in time, so the
/// connections it held come back.
#[test]
fn stalled_bodies_hold_their_connections_only_for_the_read_time() {
    let h = gardened();
    let s = Serving::start(
        &h,
        &["--url", PUBLIC],
        &[("BRAIN_TEST_REMOTE_READ_MS", "1500")],
        READY,
    );
    let stalled =
        "POST /register HTTP/1.1\r\nhost: 127.0.0.1\r\ncontent-length: 100\r\n\r\n{\"a\":";
    let held: Vec<TcpStream> = (0..32)
        .map(|_| {
            let mut c = TcpStream::connect(("127.0.0.1", s.port)).unwrap();
            c.write_all(stalled.as_bytes()).unwrap();
            c
        })
        .collect();
    std::thread::sleep(Duration::from_millis(300));
    let get = "GET /.well-known/oauth-protected-resource HTTP/1.1\r\nhost: 127.0.0.1\r\nconnection: close\r\n\r\n";
    assert_eq!(s.raw(get, Duration::from_secs(1)), "", "a 33rd is closed");
    for mut c in held {
        c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut back = String::new();
        let _ = c.read_to_string(&mut back);
        assert!(back.starts_with("HTTP/1.1 408"), "{back}");
    }
    let back = s.raw(get, Duration::from_secs(10));
    assert!(back.starts_with("HTTP/1.1 200"), "{back}");
    // Headers that stall, and a connection that sends nothing, are closed in the same time.
    for sent in ["GET / HTTP/1.1\r\nhost: 127.0.0.1\r\n", ""] {
        let started = Instant::now();
        let back = s.raw(sent, Duration::from_secs(10));
        assert!(!back.contains("200"), "{back}");
        assert!(started.elapsed() < Duration::from_secs(5), "{sent:?}");
    }
}

#[test]
fn a_body_past_the_cap_is_refused() {
    let h = gardened();
    let s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    let r = s
        .http
        .post(format!("{}/elsewhere", s.local))
        .body(vec![b'a'; 16 * 1024 + 1])
        .send()
        .unwrap();
    assert_eq!(r.status(), 413);
    let r = s
        .http
        .post(format!("{}/elsewhere", s.local))
        .body(vec![b'a'; 16 * 1024])
        .send()
        .unwrap();
    assert_eq!(r.status(), 404, "a body at the cap is read");
}

/// Out of file descriptors, a connection cannot be taken: that is said, and the server goes on
/// to answer once they are back.
#[cfg(target_os = "linux")]
#[test]
fn a_connection_that_cannot_be_taken_does_not_end_the_server() {
    let h = gardened();
    let mut s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    let pid = s.child.id().to_string();
    let open = std::fs::read_dir(format!("/proc/{pid}/fd"))
        .unwrap()
        .count();
    let limit = |soft: &str| {
        let out = std::process::Command::new("prlimit")
            .args(["--pid", &pid, &format!("--nofile={soft}:")])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    };
    limit(&open.to_string());
    let waiting = TcpStream::connect(("127.0.0.1", s.port)).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert!(s.child.try_wait().unwrap().is_none(), "{}", s.stderr());
    limit("1024");
    drop(waiting);
    let r = s.get("/.well-known/oauth-protected-resource");
    assert_eq!(r.status(), 200);
    h.run(&["remote", "off"]);
    assert!(s.stopped_within(Duration::from_secs(5)));
    let err = s.stderr();
    assert_eq!(
        err.matches("a connection could not be taken").count(),
        1,
        "{err}"
    );
}

#[test]
fn an_address_or_tailscale_is_named() {
    let h = gardened();
    let out = h.brain().args(["remote", "on"]).output().unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("--url, or use --tailscale"), "{err}");
}

/// A stand-in `tailscale` that answers as one signed in, with `funnel` as its Funnel's status,
/// and keeps what it was asked.
#[cfg(unix)]
fn fake_tailscale(h: &Home, funnel: &str) -> (String, std::path::PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let log = h.user.path().join("tailscale.log");
    let bin = h.user.path().join("tailscale");
    std::fs::write(
        &bin,
        format!(
            "#!/bin/sh\necho \"$*\" >> '{}'\ncase \"$*\" in\n  'status --json') echo '{{\"Self\":{{\"DNSName\":\"desk.tail1.ts.net.\"}}}}' ;;\n  'funnel status --json') echo '{funnel}' ;;\nesac\n",
            log.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    (bin.to_str().unwrap().to_string(), log)
}

#[cfg(unix)]
#[test]
fn tailscale_funnel_is_turned_on_and_off_with_it() {
    let h = gardened();
    let (bin, log) = fake_tailscale(&h, "{}");
    let mut s = Serving::start(&h, &["--tailscale"], &[("BRAIN_TAILSCALE", &bin)], READY);
    assert!(
        s.said
            .iter()
            .any(|l| l == "brain is reachable at https://desk.tail1.ts.net/mcp"),
        "{:?}",
        s.said
    );
    let asked = std::fs::read_to_string(&log).unwrap();
    assert!(
        asked.contains(&format!("funnel --bg {}", s.port)),
        "{asked}"
    );
    let off = h
        .brain()
        .env("BRAIN_TAILSCALE", &bin)
        .args(["remote", "off"])
        .output()
        .unwrap();
    assert!(off.status.success());
    assert!(s.stopped_within(Duration::from_secs(5)));
    let asked = std::fs::read_to_string(&log).unwrap();
    assert!(asked.ends_with("funnel --https=443 off\n"), "{asked}");
    assert_eq!(asked.matches("off").count(), 1, "{asked}");
}

/// A server that ended without turning its Funnel off leaves the marker, and off turns it off.
#[cfg(unix)]
#[test]
fn a_funnel_left_on_by_a_crash_is_turned_off_by_off() {
    let h = gardened();
    let (bin, log) = fake_tailscale(&h, "{}");
    let mut s = Serving::start(&h, &["--tailscale"], &[("BRAIN_TAILSCALE", &bin)], READY);
    s.child.kill().unwrap();
    s.child.wait().unwrap();
    assert!(!std::fs::read_to_string(&log).unwrap().contains("off"));
    let off = h
        .brain()
        .env("BRAIN_TAILSCALE", &bin)
        .args(["remote", "off"])
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&off.stdout);
    assert!(
        said.contains("was not reachable remotely. Tailscale Funnel is off."),
        "{said}"
    );
    assert!(
        std::fs::read_to_string(&log)
            .unwrap()
            .ends_with("funnel --https=443 off\n")
    );
    // The marker is gone, so a second off asks nothing of Tailscale.
    let again = h.run(&["remote", "off"]);
    assert!(!again.contains("Funnel"), "{again}");
}

#[cfg(unix)]
#[test]
fn a_funnel_already_serving_is_left_alone() {
    let h = gardened();
    let (bin, log) = fake_tailscale(&h, r#"{"Web":{"desk.tail1.ts.net:443":{}}}"#);
    let out = h
        .brain()
        .env("BRAIN_TAILSCALE", &bin)
        .args(["remote", "on", "--tailscale", "--port", "0"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("which brain leaves alone"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let asked = std::fs::read_to_string(&log).unwrap();
    assert!(!asked.contains("--bg") && !asked.contains("off"), "{asked}");
    let status = h.run(&["remote", "off"]);
    assert!(!status.contains("Funnel"), "no marker is left: {status}");
}

#[test]
fn a_sign_in_goes_back_only_to_an_allowed_app_and_only_with_the_code_on_screen() {
    let h = gardened();
    let mut s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    for redirects in [json!(["https://elsewhere.example/callback"]), json!([])] {
        let r = s
            .http
            .post(format!("{}/register", s.local))
            .json(&json!({"client_name": "Claude", "redirect_uris": redirects}))
            .send()
            .unwrap();
        assert_eq!(r.status(), 400, "{redirects}");
        assert_eq!(r.json::<Value>().unwrap()["error"], "invalid_redirect_uri");
    }

    let client = s.client(CALLBACK);
    let query = form_urlencoded::Serializer::new(String::new())
        .extend_pairs(asked(&client))
        .finish();
    let page = s.get(&format!("/authorize?{query}"));
    assert_eq!(page.status(), 200);
    assert_eq!(page.headers()["x-frame-options"], "DENY");
    // The form's redirect back to the app is held to form-action, so each callback is named.
    let csp = page.headers()["content-security-policy"].to_str().unwrap();
    assert!(
        csp.contains(&format!("form-action 'self' {CALLBACK};")),
        "{csp}"
    );
    let page = page.text().unwrap();
    assert!(page.contains("Let Claude reach your brain?"), "{page}");
    assert!(
        page.contains("It signs in for https://claude.ai."),
        "{page}"
    );
    assert!(page.contains("It cannot change anything."), "{page}");

    // The app's own request is checked, and what is wrong is said on the page, never sent on.
    let changed = |k: &'static str, v: Option<&str>| {
        let mut q: Vec<(&str, String)> = asked(&client)
            .into_iter()
            .filter(|(n, _)| *n != k)
            .collect();
        q.extend(v.map(|v| (k, v.to_string())));
        q.extend([("pairing_code", s.code()), ("answer", "allow".into())]);
        q
    };
    for (k, v) in [
        ("code_challenge_method", None),
        ("code_challenge_method", Some("plain")),
        (
            "redirect_uri",
            Some("https://claude.ai/api/mcp/auth_callback/"),
        ),
        ("resource", Some("https://elsewhere.example/mcp")),
    ] {
        let r = s.post_form("/authorize", &changed(k, v));
        assert_eq!(r.status(), 400, "{k} {v:?}");
        assert!(r.headers().get("location").is_none());
    }

    let mut denied = asked(&client).to_vec();
    denied.push(("answer", "deny".into()));
    let back = location_query(&s.post_form("/authorize", &denied));
    assert_eq!(back["error"], "access_denied");
    assert!(!back.contains_key("code"));

    // The code typed is used up, and the next is printed.
    let used = s.code();
    s.allow(&client, &used);
    assert_ne!(s.code(), used);
}

/// Each sign-in step takes twenty a minute, in all, and then says how long to wait.
#[test]
fn each_sign_in_step_takes_twenty_a_minute() {
    let h = gardened();
    let s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    let clients: Vec<String> = (0..20).map(|_| s.client(CALLBACK)).collect();
    let r = s.register(CALLBACK);
    assert_eq!(r.status(), 429);
    assert!(r.headers().contains_key("retry-after"));
    let mut denied = asked(&clients[0]).to_vec();
    denied.push(("answer", "deny".into()));
    for _ in 0..20 {
        assert_eq!(s.post_form("/authorize", &denied).status(), 303);
    }
    assert_eq!(s.post_form("/authorize", &denied).status(), 429);
}

#[test]
fn a_wrong_pairing_code_is_said_on_the_page_and_a_used_one_is_refused() {
    let h = gardened();
    let mut s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    let client = s.client(CALLBACK);
    let mut wrong = asked(&client).to_vec();
    wrong.extend([
        ("pairing_code", "AAAA-AAAA".into()),
        ("answer", "allow".into()),
    ]);
    let r = s.post_form("/authorize", &wrong);
    assert_eq!(r.status(), 200);
    assert!(r.text().unwrap().contains("That is not the pairing code"));
    let used = s.code();
    assert_eq!(s.allow(&client, &used).len(), 43);
    let mut again = asked(&client).to_vec();
    again.extend([("pairing_code", used), ("answer", "allow".into())]);
    let r = s.post_form("/authorize", &again);
    assert_eq!(r.status(), 200);
    assert!(r.headers().get("location").is_none());
}

#[test]
fn another_apps_redirect_is_allowed_only_once_named() {
    let h = gardened();
    let app = "https://app.example/oauth/callback";
    let s = Serving::start(&h, &["--url", PUBLIC, "--allow-redirect", app], &[], READY);
    let client = s.client(app);
    let mut q: Vec<(&str, String)> = asked(&client).to_vec();
    q.retain(|(k, _)| *k != "redirect_uri");
    q.push(("redirect_uri", app.into()));
    let query = form_urlencoded::Serializer::new(String::new())
        .extend_pairs(q)
        .finish();
    let page = s.get(&format!("/authorize?{query}"));
    let csp = page.headers()["content-security-policy"].to_str().unwrap();
    assert!(csp.contains(&format!("'self' {CALLBACK} {app};")), "{csp}");
    // Its origin is one a browser may send from.
    let r = s
        .http
        .get(format!("{}/.well-known/oauth-protected-resource", s.local))
        .header("origin", "https://app.example")
        .send()
        .unwrap();
    assert_eq!(r.status(), 200);
    let out = h
        .brain()
        .args([
            "remote",
            "on",
            "--url",
            PUBLIC,
            "--allow-redirect",
            "https://app.example/a;b",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("not an https address"));
}

/// An app trades its code, with its verifier, for tokens, and a refresh token for new ones.
#[test]
fn an_app_trades_its_code_for_tokens_and_refreshes_them() {
    let h = gardened();
    let mut s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    let client = s.client(CALLBACK);
    let code = s.code();
    let code = s.allow(&client, &code);
    let trade = |code: &str, verifier: &str| {
        s.post_form(
            "/token",
            &[
                ("grant_type", "authorization_code"),
                ("code", code),
                ("redirect_uri", CALLBACK),
                ("client_id", &client),
                ("code_verifier", verifier),
                ("resource", &format!("{PUBLIC}/mcp")),
            ],
        )
    };
    let r = trade(&code, VERIFIER);
    assert_eq!(r.status(), 200);
    let tokens: Value = r.json().unwrap();
    assert_eq!(tokens["token_type"], "Bearer");
    assert_eq!(tokens["expires_in"], 3600);
    assert_eq!(trade(&code, VERIFIER).status(), 400, "a code is used once");

    let refresh = |token: &str, resource: &str| {
        s.post_form(
            "/token",
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", token),
                ("client_id", &client),
                ("resource", resource),
            ],
        )
    };
    let old = tokens["refresh_token"].as_str().unwrap();
    let r = refresh(old, "https://elsewhere.example/mcp");
    assert_eq!(r.status(), 400);
    assert_eq!(r.json::<Value>().unwrap()["error"], "invalid_target");
    let r = refresh(old, &format!("{PUBLIC}/mcp"));
    assert_eq!(r.status(), 200);
    let next: Value = r.json().unwrap();
    let r = refresh(old, "");
    assert_eq!(r.status(), 400);
    assert_eq!(r.json::<Value>().unwrap()["error"], "invalid_grant");
    // That second use ended the family, so the token it replaced is dead too.
    let r = refresh(next["refresh_token"].as_str().unwrap(), "");
    assert_eq!(r.status(), 400);
    let r = s.post_form("/token", &[("grant_type", "password")]);
    assert_eq!(
        r.json::<Value>().unwrap()["error"],
        "unsupported_grant_type"
    );
}

/// A signed-in app reaches the reading tools and nothing else, and no reply carries the brief.
#[test]
fn a_signed_in_app_reads_with_the_reading_tools_alone() {
    let h = gardened();
    h.put(
        "due.md",
        "---\nowner: riley\nreview: 2020-01-01\n---\n# Lease\n\nCheck it.\n",
    );
    h.run(&["index"]);
    let mut s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    assert!(
        s.said
            .iter()
            .any(|l| l.contains("search and due, reading only"))
    );
    let r = s
        .http
        .post(format!("{}/mcp", s.local))
        .body("{}")
        .send()
        .unwrap();
    assert_eq!(r.status(), 401);
    let asks = r.headers()["www-authenticate"].to_str().unwrap();
    let pointer =
        format!("resource_metadata=\"{PUBLIC}/.well-known/oauth-protected-resource/mcp\"");
    assert!(
        asks.contains(&pointer) && !asks.contains("error="),
        "{asks}"
    );
    let (status, _) = s.rpc_as("not-a-token", "2025-11-25", "tools/list", json!({}));
    assert_eq!(status, 401);

    let token = s.sign_in();
    assert_eq!(
        s.tools(&token),
        ["due", "search_company", "search_my_brain"]
    );
    let found = s.call(
        &token,
        "search_my_brain",
        json!({"query": "watering tomato beds"}),
    );
    assert!(found.contains("watered on Tuesdays"), "{found}");
    assert!(!found.contains("brain-notes"), "no brief: {found}");
    // A save with arguments capture would take is refused as a tool this server does not have.
    let saved = s.rpc(
        &token,
        "tools/call",
        json!({"name": "capture", "arguments": {"text": "Water the beans on Fridays."}}),
    );
    assert_eq!(saved["error"]["message"], "tool not found", "{saved}");
    let due = s.call(&token, "due", json!({}));
    assert!(
        due.contains("due.md") && !due.contains("brain-notes"),
        "{due}"
    );
}

#[test]
fn saving_is_served_only_once_turned_on() {
    let h = gardened();
    let mut s = Serving::start(&h, &["--url", PUBLIC, "--writes"], &[], READY);
    let token = s.sign_in();
    let tools = s.tools(&token);
    assert_eq!(
        tools,
        [
            "capture",
            "correct",
            "due",
            "search_company",
            "search_my_brain"
        ]
    );
    let saved = s.call(
        &token,
        "capture",
        json!({"text": "Water the beans on Fridays."}),
    );
    assert!(saved.starts_with("Saved to the inbox:"), "{saved}");
}

/// Claude asks `server/discover` first and keeps no session, as the 2026-07-28 protocol has it.
#[test]
fn the_newest_protocol_is_answered_without_a_session() {
    let h = gardened();
    let mut s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    let token = s.sign_in();
    let meta = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": {"name": "test", "version": "1"},
        "io.modelcontextprotocol/clientCapabilities": {},
    });
    let (_, found) = s.rpc_as(
        &token,
        "2026-07-28",
        "server/discover",
        json!({"_meta": meta}),
    );
    let versions = found["result"]["supportedVersions"].as_array();
    assert!(
        versions.is_some_and(|v| v.contains(&json!("2026-07-28"))),
        "{found}"
    );
    let (_, listed) = s.rpc_as(&token, "2026-07-28", "tools/list", json!({"_meta": meta}));
    assert_eq!(
        listed["result"]["tools"].as_array().map(Vec::len),
        Some(3),
        "{listed}"
    );
}

/// A token has 120 MCP requests a minute, and a request body is at most 256 KiB, read only once
/// the token is good.
#[test]
fn a_token_has_120_requests_a_minute_of_at_most_256_kib() {
    let h = gardened();
    let mut s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    let token = s.sign_in();
    let post = |token: &str, body: Vec<u8>| {
        (s.http.post(format!("{}/mcp", s.local)))
            .bearer_auth(token)
            .header("accept", "application/json, text/event-stream")
            .header("content-type", "application/json")
            .body(body)
            .send()
            .unwrap()
    };
    assert_eq!(post("not-a-token", vec![b' '; 300 * 1024]).status(), 401);
    let mut padded = br#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}"#.to_vec();
    padded.resize(256 * 1024, b' ');
    assert_eq!(
        post(&token, padded.clone()).status(),
        200,
        "a body at the cap is read"
    );
    padded.push(b' ');
    assert_eq!(post(&token, padded).status(), 413);
    for _ in 2..120 {
        let (status, _) = s.rpc_as(&token, "2025-11-25", "tools/list", json!({}));
        assert_eq!(status, 200);
    }
    let (status, _) = s.rpc_as(&token, "2025-11-25", "tools/list", json!({}));
    assert_eq!(status, 429);
}

/// A note tagged no-ai that would be due, answer a search and be corrected.
const TAGGED: &str = "---\ntags: [no-ai]\nowner: riley\nreview: 2020-01-01\n---\n# Kelp mix\n\nThe tomato beds are fed the kelp mix.\n";

/// A note or a room post tagged no-ai is as though it were not there for a signed-in app: in a
/// search with rooms, in due, and to correct, whatever the build's features.
#[test]
fn a_no_ai_note_or_post_never_reaches_a_signed_in_app() {
    let h = gardened();
    h.put("kelp.md", TAGGED);
    h.put(
        "rooms/squads/20261201T080000Z-p.md",
        "---\nauthor: lane\n---\nthe tomato kelp batch is mixed #no-ai\n",
    );
    h.run(&["index"]);
    let mut s = Serving::start(&h, &["--url", PUBLIC, "--writes"], &[], READY);
    let token = s.sign_in();
    let asked = json!({"query": "tomato kelp mix", "include_rooms": true});
    let found = s.call(&token, "search_my_brain", asked);
    assert!(!found.contains("kelp"), "{found}");
    let due = s.call(&token, "due", json!({}));
    assert!(!due.contains("kelp"), "{due}");
    let fix = json!({"target": "kelp.md", "correction": "Feed them on Mondays."});
    let fixed = s.rpc(
        &token,
        "tools/call",
        json!({"name": "correct", "arguments": fix}),
    );
    assert_eq!(fixed["result"]["isError"], true, "{fixed}");
    assert!(
        !fixed.to_string().to_lowercase().contains("kelp"),
        "{fixed}"
    );
    // The person at a terminal still reads it.
    assert!(h.run(&["search", "tomato kelp mix"]).contains("kelp.md"));
}

/// Nor is it among the closest notes of a gap.
#[test]
fn a_no_ai_note_is_not_among_the_closest_notes_of_a_gap() {
    let h = Home::new();
    h.init();
    h.put("acme.md", "the acme account renews in march #no-ai\n");
    let out = (h.brain().env("BRAIN_TEST_EMBEDDER", "1").arg("index"))
        .output()
        .unwrap();
    assert!(out.status.success());
    let env = [("BRAIN_TEST_EMBEDDER", "1")];
    let mut s = Serving::start(&h, &["--url", PUBLIC], &env, READY);
    let token = s.sign_in();
    let found = s.call(
        &token,
        "search_my_brain",
        json!({"query": "what is the wifi password"}),
    );
    assert!(found.contains("logged as a gap"), "{found}");
    assert!(!found.contains("acme"), "{found}");
}

/// Nor is a past session's exchange that names the tag, and search_company never reads a note
/// that is not shared.
#[test]
fn past_sessions_hold_back_the_tag_and_the_company_search_private_notes() {
    let ort = std::env::var("ORT_DYLIB_PATH")
        .expect("set ORT_DYLIB_PATH (scripts/fetch-ort.sh); CI does");
    let h = super::mcp::with_sessions(
        &[(
            "private/plan.md",
            "# Glaze plan\n\nThe celadon glaze is mixed in spring.\n",
        )],
        &[
            (
                "s1",
                "/work/kiln",
                "where is the celadon glaze kept",
                "On the top shelf. #no-ai",
            ),
            (
                "s2",
                "/work/kiln",
                "where is the celadon glaze kept",
                "In the kiln shed.",
            ),
        ],
    );
    h.share_all();
    let mut s = Serving::start(&h, &["--url", PUBLIC], &[("ORT_DYLIB_PATH", &ort)], READY);
    let token = s.sign_in();
    let asked = json!({"query": "where is the celadon glaze kept"});
    let found = s.call(&token, "search_my_brain", asked.clone());
    assert!(found.contains("kiln shed"), "{found}");
    assert!(!found.contains("top shelf"), "{found}");
    let company = s.call(&token, "search_company", asked);
    assert!(
        !company.contains("plan.md") && !company.contains("<session"),
        "{company}"
    );
}
