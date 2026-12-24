//! `brain remote`: served on this computer alone, to the public address the person's own tunnel
//! carries, and stopped by `brain remote off`.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, ChildStdout, Stdio};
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
    /// Started with `args` after `remote on --port 0`, waiting for `ready`.
    pub(crate) fn start(h: &Home, args: &[&str], env: &[(&str, &str)], ready: &str) -> Serving {
        let mut child = h
            .command()
            .args(["remote", "on", "--port", "0"])
            .args(args)
            .envs(env.iter().copied())
            // Open for as long as this is, so a child that reads it waits.
            .stdin(Stdio::piped())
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
            port: 0,
            local: String::new(),
            http: Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(30))
                .build()
                .unwrap(),
        };
        s.wait_for(ready);
        // The one the system picked, as brain says it: one picked here could be taken before
        // the child binds it.
        s.port = (s.said.iter())
            .find_map(|l| l.strip_prefix("It listens on http://127.0.0.1:"))
            .and_then(|rest| rest.split_once(',')?.0.parse().ok())
            .unwrap_or_else(|| panic!("no port in {:?}", s.said));
        s.local = format!("http://127.0.0.1:{}", s.port);
        s
    }

    /// A new app, signed in: its id and its refresh token.
    fn signed_in(&mut self) -> (String, String) {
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
        assert_eq!(r.status(), 200, "the trade");
        let tokens: Value = r.json().unwrap();
        (
            client,
            tokens["refresh_token"].as_str().unwrap().to_string(),
        )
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

    /// Read off the wire: a client drops a HEAD's body unseen. The headers are the GET's.
    fn assert_head_is_get_without_its_body(&self, path: &str) {
        let sent = |method: &str| {
            let ask =
                format!("{method} {path} HTTP/1.1\r\nhost: 127.0.0.1\r\nconnection: close\r\n\r\n");
            let back = self.raw(&ask, Duration::from_secs(10));
            let (head, body) = back.split_once("\r\n\r\n").expect(&back);
            let head: Vec<String> = head
                .lines()
                .filter(|l| !l.starts_with("date:"))
                .map(str::to_string)
                .collect();
            (head, body.to_string())
        };
        let (get, head) = (sent("GET"), sent("HEAD"));
        assert!(head.0[0].starts_with("HTTP/1.1 200"), "{path}: {head:?}");
        assert_eq!(head.0, get.0, "{path}");
        assert_eq!(head.1, "", "{path}");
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
        self.form(path, pairs).send().unwrap()
    }

    fn form<K: AsRef<str>, V: AsRef<str>>(
        &self,
        path: &str,
        pairs: &[(K, V)],
    ) -> reqwest::blocking::RequestBuilder {
        let body = form_urlencoded::Serializer::new(String::new())
            .extend_pairs(pairs)
            .finish();
        self.http
            .post(format!("{}{path}", self.local))
            .header("content-type", "application/x-www-form-urlencoded")
            .body(body)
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

    /// The page `client` sends the person's browser to.
    pub(crate) fn page(&self, client: &str) -> Response {
        let query = form_urlencoded::Serializer::new(String::new())
            .extend_pairs(asked(client))
            .finish();
        self.get(&format!("/authorize?{query}"))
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

    #[cfg(unix)]
    pub(crate) fn signal(&self, name: &str) {
        let kill = std::process::Command::new("kill")
            .args([format!("-{name}"), self.child.id().to_string()])
            .status();
        assert!(kill.unwrap().success());
    }

    /// Every line it printed after the last one waited for, once it has ended.
    #[cfg(unix)]
    pub(crate) fn rest(&self) -> String {
        self.lines.iter().collect::<Vec<_>>().join("\n")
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
            .any(|l| l == "brain's address is https://brain.example/mcp"),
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
    let openid = s.get("/.well-known/openid-configuration");
    assert_eq!(openid.headers()["cache-control"], "no-store");
    assert_eq!(openid.headers()["x-content-type-options"], "nosniff");
    assert_eq!(openid.json::<Value>().unwrap(), server);
    assert_eq!(
        server["token_endpoint_auth_methods_supported"],
        json!(["none"])
    );

    let status = h.run(&["remote", "status"]);
    assert!(status.starts_with("brain remote is running;"), "{status}");
    let again = h
        .brain()
        .args(["remote", "on", "--url", PUBLIC, "--port", "0"])
        .output()
        .unwrap();
    assert!(!again.status.success());
    assert!(String::from_utf8_lossy(&again.stderr).contains("already running"));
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
    let r = s
        .http
        .get(format!("{}{resource}", s.local))
        .header("host", "Brain.Example")
        .header("origin", PUBLIC)
        .send()
        .unwrap();
    assert_eq!(r.status(), 200);
    // HTTP lets the port be empty.
    let raw = format!("GET {resource} HTTP/1.1\r\nhost: localhost:\r\nconnection: close\r\n\r\n");
    let back = s.raw(&raw, Duration::from_secs(10));
    assert!(back.starts_with("HTTP/1.1 200"), "{back}");
}

/// A request line that names another host is not let past on its `Host` header.
#[test]
fn a_target_that_names_another_host_is_refused() {
    let h = gardened();
    let s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    for (authority, status) in [("rebound.example", 403), ("brain.example", 200)] {
        let raw = format!(
            "GET http://{authority}/.well-known/oauth-protected-resource HTTP/1.1\r\nhost: 127.0.0.1\r\nconnection: close\r\n\r\n"
        );
        let back = s.raw(&raw, Duration::from_secs(10));
        assert!(
            back.starts_with(&format!("HTTP/1.1 {status}")),
            "{authority}: {back}"
        );
    }
}

#[test]
fn a_metadata_path_takes_get_and_head_alone() {
    let h = gardened();
    let s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    for path in [
        "/.well-known/oauth-protected-resource",
        "/.well-known/oauth-protected-resource/mcp",
        "/.well-known/oauth-authorization-server",
        "/.well-known/openid-configuration",
    ] {
        let r = s.http.post(format!("{}{path}", s.local)).send().unwrap();
        assert_eq!(r.status(), 405, "{path}");
        assert_eq!(r.headers()["allow"], "GET, HEAD", "{path}");
        s.assert_head_is_get_without_its_body(path);
    }
}

/// A header named twice is not judged by its first value alone.
#[test]
fn a_second_host_or_origin_is_not_passed_over() {
    let h = gardened();
    let s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    for twice in [
        "host: 127.0.0.1\r\nhost: rebound.example\r\n",
        "host: 127.0.0.1\r\norigin: https://brain.example\r\norigin: https://elsewhere.example\r\n",
        "host: 127.0.0.1:99999\r\n",
        "host: 127.0.0.1:+80\r\n",
    ] {
        let raw = format!(
            "GET /.well-known/oauth-protected-resource HTTP/1.1\r\n{twice}connection: close\r\n\r\n"
        );
        let back = s.raw(&raw, Duration::from_secs(10));
        assert!(back.starts_with("HTTP/1.1 403"), "{twice}: {back}");
    }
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
    // Closed, not left waiting: a read that only timed out would answer with nothing too.
    let mut extra = TcpStream::connect(("127.0.0.1", s.port)).unwrap();
    extra
        .set_read_timeout(Some(Duration::from_secs(1)))
        .unwrap();
    let _ = extra.write_all(get.as_bytes());
    match extra.read(&mut [0; 1]) {
        Ok(0) => {}
        // Windows may say aborted where the others say reset.
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted
            ) => {}
        other => panic!("a 33rd is closed: {other:?}"),
    }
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

/// A connection does not last for ever, however busy: what is in flight is answered and it is
/// closed.
#[test]
fn a_connection_gives_its_place_back_after_its_life() {
    let h = gardened();
    let s = Serving::start(
        &h,
        &["--url", PUBLIC],
        &[
            ("BRAIN_TEST_REMOTE_LIFE_MS", "1000"),
            ("BRAIN_TEST_REMOTE_READ_MS", "3000"),
        ],
        READY,
    );
    let connect = || {
        let c = TcpStream::connect(("127.0.0.1", s.port)).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        c
    };
    let mut slow = connect();
    let head = "POST /elsewhere HTTP/1.1\r\nhost: 127.0.0.1\r\ncontent-length: 2\r\n\r\n";
    slow.write_all(head.as_bytes()).unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    slow.write_all(b"ab").unwrap();
    let mut back = String::new();
    let _ = slow.read_to_string(&mut back);
    assert!(back.starts_with("HTTP/1.1 404"), "{back}");

    let get = "GET /.well-known/oauth-protected-resource HTTP/1.1\r\nhost: 127.0.0.1\r\n\r\n";
    let mut busy = connect();
    let started = Instant::now();
    let mut answer = [0; 4096];
    while busy.write_all(get.as_bytes()).is_ok() && busy.read(&mut answer).is_ok_and(|n| n > 0) {
        assert!(started.elapsed() < Duration::from_secs(3), "still served");
        std::thread::sleep(Duration::from_millis(100));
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
    fail_an_accept(&mut s);
    h.run(&["remote", "off"]);
    assert!(s.stopped_within(Duration::from_secs(5)));
    let err = s.stderr();
    assert_eq!(
        err.matches("a connection could not be taken").count(),
        1,
        "{err}"
    );
}

/// Saying so must not end it either, where stderr is closed.
#[cfg(target_os = "linux")]
#[test]
fn a_connection_that_cannot_be_taken_is_survived_with_stderr_closed() {
    let h = gardened();
    let mut s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    drop(s.child.stderr.take());
    fail_an_accept(&mut s);
}

/// Takes `s`'s descriptors from it over one connection, and sees it answer once they are back.
#[cfg(target_os = "linux")]
fn fail_an_accept(s: &mut Serving) {
    let pid = s.child.id().to_string();
    let open: Vec<usize> = std::fs::read_dir(format!("/proc/{pid}/fd"))
        .unwrap()
        .map(|fd| fd.unwrap().file_name().to_str().unwrap().parse().unwrap())
        .collect();
    // The limit bounds a descriptor's number, not how many are open: a gap below it is handed out.
    let free = (0..).find(|n| !open.contains(n)).unwrap();
    let limit = |soft: &str| {
        let out = std::process::Command::new("prlimit")
            .args(["--pid", &pid, &format!("--nofile={soft}:")])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    };
    limit(&free.to_string());
    let waiting = TcpStream::connect(("127.0.0.1", s.port)).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let ended = s.child.try_wait().unwrap();
    assert!(ended.is_none(), "{ended:?}: {}", s.stderr());
    limit("1024");
    drop(waiting);
    let r = s.get("/.well-known/oauth-protected-resource");
    assert_eq!(r.status(), 200);
}

/// Ctrl-C, SIGTERM and a closed terminal end it as `brain remote off` does, not where it stands.
#[cfg(unix)]
#[test]
fn every_stop_signal_ends_it_in_order() {
    let h = gardened();
    for signal in ["INT", "TERM", "HUP"] {
        let mut s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
        s.signal(signal);
        s.wait_for("brain is no longer reachable remotely.");
        assert!(s.child.wait().unwrap().success(), "{signal}");
    }
}

#[test]
fn an_address_or_tailscale_is_named() {
    let h = gardened();
    let out = h.brain().args(["remote", "on"]).output().unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("--url, or use --tailscale"), "{err}");
}

/// A stand-in `tailscale`, signed in, which keeps what it was asked. Its `funnel <port>` is a
/// client that runs until it is ended, and Funnel serves the port for as long as one does.
#[cfg(unix)]
struct Tailscale {
    dir: std::path::PathBuf,
    bin: String,
}

#[cfg(unix)]
impl Tailscale {
    /// `run` is how it starts its client, and `held` what Tailscale serves before that.
    fn fake(h: &Home, run: &str, held: &str) -> Tailscale {
        use std::os::unix::fs::PermissionsExt;
        let dir = h.user.path().to_path_buf();
        let bin = dir.join("tailscale");
        let script = r#"#!/bin/sh
cd 'DIR'
PATH=/usr/bin:/bin
echo "$*" >> asked
# While the file is there, for 4 s at most, the answer waits.
held() {
  if [ -f "$1" ]; then
    : > holding
    n=0
    while [ -f "$1" ] && [ $n -lt 40 ]; do sleep 0.1; n=$((n + 1)); done
  fi
}
[ "$*" != 'status --json' ] || held hold-name
case "$*" in
  'status --json') echo '{"BackendState":"Running","Self":{"DNSName":"desk.tail1.ts.net."}}' ;;
  'funnel status --json')
    if [ -f client ] && kill -0 "$(cat client)" 2>/dev/null; then
      echo '{"Foreground":{"s":{"Web":{"desk.tail1.ts.net:443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:'"$(cat port)"'"}}}}}}}'
    else
      held hold
      echo 'HELD'
    fi ;;
  'funnel '*)
    cat > stdin
    echo "$2" > port
    RUN ;;
esac
"#;
        let script = script
            .replace("DIR", dir.to_str().unwrap())
            .replace("HELD", held)
            .replace("RUN", run);
        std::fs::write(&bin, script).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let bin = bin.to_str().unwrap().to_string();
        Tailscale { dir, bin }
    }

    fn asked(&self) -> String {
        std::fs::read_to_string(self.dir.join("asked")).unwrap_or_default()
    }

    /// The client's process id, once it runs.
    fn client(&self) -> String {
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            match std::fs::read_to_string(self.dir.join("client")) {
                Ok(pid) if pid.ends_with('\n') => return pid.trim().to_string(),
                _ => assert!(Instant::now() < until, "no client in: {}", self.asked()),
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn serve(&self, h: &Home) -> Serving {
        Serving::start(
            h,
            &["--tailscale"],
            &[("BRAIN_TAILSCALE", &self.bin)],
            READY,
        )
    }
}

/// A test that fails leaves no client running.
#[cfg(unix)]
impl Drop for Tailscale {
    fn drop(&mut self) {
        let pid = std::fs::read_to_string(self.dir.join("client")).unwrap_or_default();
        if !pid.is_empty() && ps("comm=", pid.trim()).ends_with("sleep") {
            let _ = std::process::Command::new("kill").arg(pid.trim()).status();
        }
    }
}

/// How `tailscale` runs when it is the client itself, and when it is a wrapper script around it.
#[cfg(unix)]
const ITSELF: &str = "echo $$ > client; exec sleep 600";
#[cfg(unix)]
const WRAPPER: &str = "sleep 600 & echo $! > client; wait";

#[cfg(unix)]
fn ps(what: &str, pid: &str) -> String {
    let out = std::process::Command::new("ps")
        .args(["-o", what, "-p", pid])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[cfg(unix)]
fn runs(pid: &str) -> bool {
    let state = ps("stat=", pid);
    !state.is_empty() && !state.starts_with('Z')
}

/// Funnel is a child in brain's own process group, never left to Tailscale with --bg, with no
/// standard input to wait on, and off ends it.
#[cfg(unix)]
#[test]
fn tailscale_funnel_runs_as_a_child_for_as_long_as_it_serves() {
    let h = gardened();
    let ts = Tailscale::fake(&h, ITSELF, "{}");
    let mut s = ts.serve(&h);
    assert!(
        s.said
            .iter()
            .any(|l| l == "brain's address is https://desk.tail1.ts.net/mcp"),
        "{:?}",
        s.said
    );
    assert!(
        s.said
            .iter()
            .any(|l| l.ends_with("where Tailscale Funnel forwards.")),
        "{:?}",
        s.said
    );
    let client = ts.client();
    let asked = ts.asked();
    assert!(asked.contains(&format!("funnel {}\n", s.port)), "{asked}");
    assert!(!asked.contains("--bg"), "{asked}");
    assert_eq!(ps("pgid=", &client), ps("pgid=", &s.child.id().to_string()));
    h.run(&["remote", "off"]);
    assert!(!runs(&client), "off waits for the client to end");
    s.wait_for("brain is no longer reachable remotely.");
    assert!(s.child.wait().unwrap().success());
    assert!(!s.rest().contains("still serves"));
}

/// On the PATH, a `tailscale` without an execute bit is passed over for the one after it. Linux
/// only: on a Mac the app's own comes first, and may be the real one.
#[cfg(target_os = "linux")]
#[test]
fn a_tailscale_on_the_path_that_cannot_run_is_passed_over() {
    let h = gardened();
    let ts = Tailscale::fake(&h, "exit 1", "{}");
    let first = ts.dir.join("first");
    std::fs::create_dir(&first).unwrap();
    std::fs::write(first.join("tailscale"), "").unwrap();
    // No system folder, so nothing that goes wrong here can reach a real `tailscale`.
    let path = std::env::join_paths([&first, &ts.dir]).unwrap();
    let out = h
        .command()
        .args(["remote", "on", "--tailscale", "--port", "0"])
        .env_remove("BRAIN_TAILSCALE")
        .env("PATH", path)
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{err}");
    assert!(err.contains("tailscale funnel ended"), "{err}");
}

/// A `tailscale` that is a wrapper script finds what it runs on the PATH brain gives it.
#[cfg(unix)]
#[test]
fn what_tailscale_runs_is_not_looked_for_in_the_current_folder() {
    let h = gardened();
    let (bin, cloned) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let tailscale = bin.path().join("tailscale");
    super::connect::script(&tailscale, "helper\nexit 1");
    let ran = cloned.path().join("ran");
    super::connect::script(
        &cloned.path().join("helper"),
        &format!(": > '{}'", ran.display()),
    );
    let out = h
        .brain()
        .args(["remote", "on", "--tailscale", "--port", "0"])
        .current_dir(&cloned)
        .env("BRAIN_TAILSCALE", &tailscale)
        .env("PATH", ".")
        .output()
        .unwrap();
    assert!(!out.status.success(), "{out:?}");
    assert!(!ran.exists(), "{out:?}");
}

/// A name `BRAIN_TAILSCALE` gives without its folders would be looked up on the PATH, so the file
/// checked would not be the one run.
#[cfg(unix)]
#[test]
fn brain_tailscale_is_a_full_path() {
    let h = gardened();
    let ts = Tailscale::fake(&h, "exit 1", "{}");
    let out = h
        .brain()
        .args(["remote", "on", "--tailscale", "--port", "0"])
        .current_dir(&ts.dir)
        .env("BRAIN_TAILSCALE", "tailscale")
        .env("PATH", ts.dir.join("none"))
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{err}");
    assert!(err.contains("where BRAIN_TAILSCALE says"), "{err}");
}

/// A name is used in lower case, as a browser sends it.
#[cfg(unix)]
#[test]
fn a_tailscale_name_is_lowercased() {
    let h = gardened();
    let ts = Tailscale::fake(&h, ITSELF, "{}");
    let script = std::fs::read_to_string(&ts.bin).unwrap();
    let script = script.replace("\"desk.tail1.ts.net.\"", "\"Desk.Tail1.TS.net.\"");
    std::fs::write(&ts.bin, script).unwrap();
    let s = ts.serve(&h);
    // Stopped before anything is asserted, so a failure leaves no client.
    ts.client();
    h.run(&["remote", "off"]);
    assert!(
        s.said
            .iter()
            .any(|l| l == "brain's address is https://desk.tail1.ts.net/mcp"),
        "{:?}",
        s.said
    );
}

/// `remote off` while `on` waits for the Tailscale call that the file `hold` holds: what
/// Tailscale was asked in all.
#[cfg(unix)]
fn asked_when_off_while_held(hold: &str) -> String {
    let h = gardened();
    let ts = Tailscale::fake(&h, ITSELF, "{}");
    let hold = ts.dir.join(hold);
    std::fs::write(&hold, "").unwrap();
    let mut brain = Reaped(
        h.command()
            .args(["remote", "on", "--tailscale", "--port", "0"])
            .env("BRAIN_TAILSCALE", &ts.bin)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let within = |file: std::path::PathBuf| {
        let until = Instant::now() + Duration::from_secs(10);
        while !file.is_file() {
            assert!(Instant::now() < until, "no {file:?}: {}", ts.asked());
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    within(ts.dir.join("holding"));
    let mut off = Reaped(h.command().args(["remote", "off"]).spawn().unwrap());
    within(h.home.path().join("data").join("remote.stop"));
    std::fs::remove_file(&hold).unwrap();
    // `off` first, which gives up in its own time: a `brain` that does not end would keep the
    // read below waiting. What it says fits in the pipe.
    assert!(off.0.wait().unwrap().success());
    let mut said = String::new();
    let mut out = brain.0.stdout.take().unwrap();
    out.read_to_string(&mut said).unwrap();
    let ended = brain.0.wait().unwrap();
    assert!(ended.success(), "{ended}");
    assert!(said.contains("no longer reachable remotely"), "{said}");
    assert!(!said.contains("brain's address"), "{said}");
    ts.asked()
}

/// An `off` while Tailscale is still being asked is seen before there is a child to start, and
/// nothing more is asked of Tailscale than the call it came in.
#[cfg(unix)]
#[test]
fn an_off_before_the_funnel_starts_none() {
    assert_eq!(asked_when_off_while_held("hold-name"), "status --json\n");
    assert_eq!(
        asked_when_off_while_held("hold"),
        "status --json\nfunnel status --json\n"
    );
}

/// A stop file that cannot be removed does not take the place of why brain ended.
#[cfg(unix)]
#[test]
fn a_stop_that_cannot_be_removed_does_not_hide_why_brain_ended() {
    let h = gardened();
    let stop = h.home.path().join("data").join("remote.stop");
    // A folder there, which removing a file does not take away.
    let run = format!("mkdir '{}'; exit 1", stop.display());
    let ts = Tailscale::fake(&h, &run, "{}");
    let out = h
        .brain()
        .args(["remote", "on", "--tailscale", "--port", "0"])
        .env("BRAIN_TAILSCALE", &ts.bin)
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("tailscale funnel ended"), "{err}");
}

/// A standard output closed before the address is printed ends nothing and leaves no client.
#[cfg(unix)]
#[test]
fn an_output_closed_before_the_address_is_printed_is_no_matter() {
    let h = gardened();
    let ts = Tailscale::fake(&h, ITSELF, "{}");
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let mut brain = Reaped(
        h.command()
            .args(["remote", "on", "--tailscale", "--port", "0"])
            .env("BRAIN_TAILSCALE", &ts.bin)
            .stdout(writer)
            .spawn()
            .unwrap(),
    );
    let client = ts.client();
    let said = h.run(&["remote", "off"]);
    assert!(said.contains("no longer reachable"), "{said}");
    let ended = brain.0.wait().unwrap();
    assert!(ended.success(), "{ended}");
    assert!(!runs(&client));
}

/// Each stop signal, sent to brain alone, ends the client too, and Ctrl-C, which the terminal
/// sends to both, is a stop like any other. The last has no screen left to print on.
#[cfg(unix)]
#[test]
fn every_stop_ends_the_funnel_client() {
    use std::os::unix::process::CommandExt;
    let h = gardened();
    let ts = Tailscale::fake(&h, ITSELF, "{}");
    for (signal, group) in [
        ("INT", false),
        ("TERM", false),
        ("INT", true),
        ("HUP", false),
    ] {
        let _ = std::fs::remove_file(ts.dir.join("client"));
        let mut brain = Reaped(
            h.command()
                .args(["remote", "on", "--tailscale", "--port", "0"])
                .env("BRAIN_TAILSCALE", &ts.bin)
                .process_group(0)
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let (_, out) = until_ready(&mut brain);
        let client = ts.client();
        // What it prints from here on goes nowhere, as in a terminal that closed.
        drop(out);
        let to = format!("{}{}", if group { "-" } else { "" }, brain.0.id());
        let sent = std::process::Command::new("kill")
            .args(["-s", signal, "--", &to])
            .status();
        assert!(sent.unwrap().success());
        let ended = brain.0.wait().unwrap();
        assert!(!runs(&client), "{signal}");
        assert!(ended.success(), "{signal}: {ended}");
    }
}

/// A stopped or signed out Tailscale still names this computer, and its client would end at once,
/// so it is said before any address is.
#[cfg(unix)]
#[test]
fn a_tailscale_that_is_not_running_is_said_before_any_address() {
    let h = gardened();
    let ts = Tailscale::fake(&h, "exit 1", "{}");
    let script = std::fs::read_to_string(&ts.bin).unwrap();
    std::fs::write(&ts.bin, script.replace("\"Running\"", "\"Stopped\"")).unwrap();
    let out = h
        .brain()
        .args(["remote", "on", "--tailscale"])
        .env("BRAIN_TAILSCALE", &ts.bin)
        .output()
        .unwrap();
    assert!(!out.status.success());
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("Tailscale is not running"), "{said}");
    assert!(out.stdout.is_empty(), "no address is announced");
    assert_eq!(ts.asked(), "status --json\n");
}

/// Each of these is refused before an address is printed, with what was wrong.
#[cfg(unix)]
#[test]
fn a_tailscale_that_answers_badly_is_named() {
    let h = gardened();
    let ts = Tailscale::fake(&h, "exit 1", "{}");
    let script = std::fs::read_to_string(&ts.bin).unwrap();
    let status = r#"'status --json') echo '{"BackendState":"Running","Self":{"DNSName":"desk.tail1.ts.net."}}' ;;"#;
    let cases = [
        (
            status.replace("desk.tail1.ts.net.", "desk."),
            "gave this computer no name",
        ),
        (
            status.replace("desk.tail1.ts.net.", "desk..ts.net."),
            "gave this computer no name",
        ),
        (
            "'status --json') echo 'logged out'; exit 1 ;;".to_string(),
            "failed: logged out",
        ),
        ("'status --json') exit 3 ;;".to_string(), "exit status: 3"),
        (
            "'status --json') echo null ;;".to_string(),
            "did not answer in JSON",
        ),
    ];
    let refused = |bin: &str, said: &str| {
        let out = h
            .brain()
            .args(["remote", "on", "--tailscale"])
            .env("BRAIN_TAILSCALE", bin)
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && err.contains(said), "{said}: {err}");
        assert!(out.stdout.is_empty(), "no address is announced");
    };
    for (answer, said) in cases {
        std::fs::write(&ts.bin, script.replace(status, &answer)).unwrap();
        refused(&ts.bin, said);
    }
    std::fs::write(&ts.bin, script.replace("echo '{}'", "echo '[1]'")).unwrap();
    refused(&ts.bin, "did not answer in JSON");
    refused("", "not on this computer");
}

/// A `tailscale` that does not answer is given up on, whether it hangs or leaves something it
/// started holding its output, so brain never waits on it while the stop signals are its own.
#[cfg(unix)]
#[test]
fn a_tailscale_that_does_not_answer_is_given_up_on() {
    let h = gardened();
    // The second's is written where `Tailscale` ends it once the test has.
    for stuck in ["exec sleep 8", "sleep 8 & echo $! > client; exit 0"] {
        let ts = Tailscale::fake(&h, "exit 1", "{}");
        let script = std::fs::read_to_string(&ts.bin).unwrap();
        let script = script.replace(
            "'status --json') ",
            &format!("'status --json') {stuck} ;;\n  'never') "),
        );
        std::fs::write(&ts.bin, script).unwrap();
        let started = Instant::now();
        let out = h
            .brain()
            .args(["remote", "on", "--tailscale"])
            .env("BRAIN_TAILSCALE", &ts.bin)
            .env("BRAIN_TEST_TAILSCALE_MS", "1000")
            .output()
            .unwrap();
        assert!(!out.status.success(), "{stuck}");
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(
            said.contains("tailscale status --json did not answer within 1s"),
            "{stuck}: {said}"
        );
        assert!(started.elapsed() < Duration::from_secs(6), "{stuck}");
    }
}

/// Until the Funnel is down the port is brain's, so nothing else on this computer can take it and
/// be served at the public address.
#[cfg(unix)]
#[test]
fn the_port_is_held_until_the_funnel_is_down() {
    let h = gardened();
    let ts = Tailscale::fake(&h, ITSELF, "{}");
    let mut s = ts.serve(&h);
    ts.client();
    let hold = ts.dir.join("hold");
    std::fs::write(&hold, "").unwrap();
    s.signal("TERM");
    // Asked once the client has ended, to see that the Funnel went with it.
    let until = Instant::now() + Duration::from_secs(10);
    while !ts.dir.join("holding").is_file() {
        assert!(Instant::now() < until, "{}", ts.asked());
        std::thread::sleep(Duration::from_millis(20));
    }
    let taken = TcpListener::bind(("127.0.0.1", s.port));
    std::fs::remove_file(&hold).unwrap();
    assert!(taken.is_err(), "the port was let go first");
    assert!(s.child.wait().unwrap().success());
}

/// With no client there is no Funnel, so brain says so and ends.
#[cfg(unix)]
#[test]
fn a_funnel_client_that_ends_ends_it() {
    let h = gardened();
    let ts = Tailscale::fake(&h, ITSELF, "{}");
    let mut s = ts.serve(&h);
    let kill = std::process::Command::new("kill").arg(ts.client()).status();
    assert!(kill.unwrap().success());
    s.wait_for("brain is no longer reachable remotely.");
    assert!(!s.child.wait().unwrap().success());
    let err = s.stderr();
    assert!(err.contains("tailscale funnel ended"), "{err}");
}

/// A `tailscale` that is a script around the client leaves it running, and the person is told
/// which process to end.
#[cfg(unix)]
#[test]
fn a_port_still_served_after_a_stop_is_said() {
    let h = gardened();
    let ts = Tailscale::fake(&h, WRAPPER, "{}");
    let mut s = ts.serve(&h);
    let client = ts.client();
    h.run(&["remote", "off"]);
    let said = format!("Tailscale Funnel still serves port {}. End the ", s.port);
    let named = s.wait_for(&said);
    assert!(runs(&client));
    assert!(
        named.starts_with(&format!("tailscale funnel {} process", s.port)),
        "{named}"
    );
}

/// Whatever Tailscale already serves, a foreground session included, is left alone.
#[cfg(unix)]
#[test]
fn a_config_already_there_is_left_alone() {
    let h = gardened();
    for held in [
        r#"{"Web":{"desk.tail1.ts.net:443":{}}}"#,
        r#"{"TCP":{"22":{"TCPForward":"127.0.0.1:22"}}}"#,
        r#"{"Foreground":{"s":{"TCP":{"443":{"HTTPS":true}}}}}"#,
    ] {
        let ts = Tailscale::fake(&h, ITSELF, held);
        let out = h
            .brain()
            .env("BRAIN_TAILSCALE", &ts.bin)
            .args(["remote", "on", "--tailscale", "--port", "0"])
            .output()
            .unwrap();
        assert!(!out.status.success(), "{held}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("which brain leaves alone"), "{err}");
        assert!(err.contains("tailscale funnel <port> process"), "{err}");
        let asked = ts.asked();
        let changes = asked.lines().filter(|l| !l.ends_with("status --json"));
        assert_eq!(changes.count(), 0, "{asked}");
    }
}

/// Without --port, a Funnel left by a crash points at a port nothing else is likely to take.
#[cfg(unix)]
#[test]
fn tailscale_is_given_a_port_the_system_picks() {
    let h = gardened();
    let ts = Tailscale::fake(&h, ITSELF, "{}");
    // 8787 being taken is no matter, whoever has it.
    let _taken = TcpListener::bind("127.0.0.1:8787");
    let mut brain = Reaped(
        h.command()
            .args(["remote", "on", "--tailscale"])
            .env("BRAIN_TAILSCALE", &ts.bin)
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    ts.client();
    let port = std::fs::read_to_string(ts.dir.join("port")).unwrap();
    let r = reqwest::blocking::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .get(format!(
            "http://127.0.0.1:{}/.well-known/oauth-protected-resource",
            port.trim()
        ))
        .send();
    h.run(&["remote", "off"]);
    assert!(brain.0.wait().unwrap().success());
    assert_ne!(port.trim(), "8787");
    assert_eq!(r.unwrap().status(), 200);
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
    let page = s.page(&client);
    assert_eq!(page.status(), 200);
    assert_eq!(page.headers()["x-frame-options"], "DENY");
    // The form's redirect back to the app is held to form-action, so each callback is named.
    let csp = page.headers()["content-security-policy"].to_str().unwrap();
    assert!(
        csp.contains(&format!("form-action 'self' {CALLBACK};")),
        "{csp}"
    );
    assert!(csp.contains("default-src 'none';"), "{csp}");
    assert!(csp.contains("frame-ancestors 'none'"), "{csp}");
    assert!(csp.contains("base-uri 'none'"), "{csp}");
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
    let not_base64url = "!".repeat(43);
    for (k, v) in [
        ("response_type", None),
        ("response_type", Some("token")),
        ("code_challenge", None),
        ("code_challenge", Some("short")),
        ("code_challenge", Some(not_base64url.as_str())),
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

    // Every letter base64url has is one a challenge may hold.
    let mut dashed = asked(&client).to_vec();
    dashed.retain(|(k, _)| *k != "code_challenge");
    dashed.extend([
        ("code_challenge", format!("{}a", "-_".repeat(21))),
        ("answer", "deny".into()),
    ]);
    assert_eq!(s.post_form("/authorize", &dashed).status(), 303);

    let mut denied = asked(&client).to_vec();
    denied.push(("answer", "deny".into()));
    let back = location_query(&s.post_form("/authorize", &denied));
    assert_eq!(back["error"], "access_denied");
    assert_eq!(back["state"], "the-apps-state");
    assert_eq!(back["iss"], PUBLIC);
    assert!(!back.contains_key("code"));

    // The code typed is used up, and the next is printed.
    let used = s.code();
    s.allow(&client, &used);
    assert_ne!(s.code(), used);
}

/// The page's form is taken with the Origin a browser posts it with, which the page's own
/// Referrer-Policy decides (Fetch, "append a request Origin header"), and from no other page: not
/// an allowed app's, and not one that names none.
#[test]
fn the_sign_in_form_is_taken_as_a_browser_posts_it() {
    let h = gardened();
    let s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    let client = s.client(CALLBACK);
    let policy = s.page(&client).headers()["referrer-policy"].clone();
    let origin = if policy == "no-referrer" {
        "null"
    } else {
        PUBLIC
    };
    let mut denied = asked(&client).to_vec();
    denied.push(("answer", "deny".into()));
    let form = |origin: &str| {
        let form = s.form("/authorize", &denied).header("origin", origin);
        form.send().unwrap().status()
    };
    assert_eq!(form(origin), 303);
    for other in ["https://claude.ai", "null"] {
        assert_eq!(form(other), 403, "{other}");
    }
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
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("not an https address"), "{err}");
    assert!(err.contains("a port from 1 to 65535"), "{err}");
    assert!(err.contains("a full IPv4 address"), "{err}");
    assert!(err.contains("no leading zero"), "{err}");
    assert!(err.contains("two hex digits"), "{err}");
}

#[test]
fn a_sign_in_path_says_which_methods_it_takes() {
    let h = gardened();
    let s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    for (path, allow) in [
        ("/register", "POST"),
        ("/authorize", "GET, HEAD, POST"),
        ("/token", "POST"),
    ] {
        let r = s.http.put(format!("{}{path}", s.local)).send().unwrap();
        assert_eq!(r.status(), 405, "{path}");
        assert_eq!(r.headers()["allow"], allow, "{path}");
    }
    // Answered as the GET is: the page of a registered app's sign-in, without its body.
    let query = form_urlencoded::Serializer::new(String::new())
        .extend_pairs(asked(&s.client(CALLBACK)))
        .finish();
    s.assert_head_is_get_without_its_body(&format!("/authorize?{query}"));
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
    let r = s.post_form("/authorize", &denied);
    assert_eq!(r.status(), 429);
    assert!(r.headers().contains_key("retry-after"));
    assert_eq!(r.headers()["x-frame-options"], "DENY");
    let kind = r.headers()["content-type"].to_str().unwrap();
    assert!(kind.starts_with("text/html"), "{kind}");
}

/// brain takes public clients alone: an app that means to send a secret is told so.
#[test]
fn an_app_with_a_secret_is_not_registered() {
    let h = gardened();
    let s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    let register = |method: Value| {
        let app = json!({"redirect_uris": [CALLBACK], "token_endpoint_auth_method": method});
        let r = (s.http.post(format!("{}/register", s.local))).json(&app);
        r.send().unwrap()
    };
    assert_eq!(register(json!("none")).status(), 201);
    assert_eq!(register(Value::Null).status(), 201);
    for method in [json!("client_secret_basic"), json!(5), json!(["none"])] {
        let r = register(method.clone());
        assert_eq!(r.status(), 400, "{method}");
        assert_eq!(
            r.json::<Value>().unwrap()["error"],
            "invalid_client_metadata"
        );
    }
}

/// What an app calls itself is shown on the page as text, never as markup.
#[test]
fn an_apps_name_is_shown_as_text() {
    let h = gardened();
    let s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    let app = json!({
        "client_name": "<img src=x onerror=alert(1)>\"'&\u{7}",
        "redirect_uris": [CALLBACK],
    });
    let r = (s.http.post(format!("{}/register", s.local)))
        .json(&app)
        .send()
        .unwrap();
    let id = r.json::<Value>().unwrap()["client_id"].clone();
    let page = s.page(id.as_str().unwrap()).text().unwrap();
    assert!(
        page.contains(
            "<h1>Let &lt;img src=x onerror=alert(1)&gt;&quot;&#39;&amp; reach your brain?</h1>"
        ),
        "{page}"
    );
    assert!(!page.contains("<img"), "{page}");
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
    assert_eq!(r.headers()["pragma"], "no-cache");
    let tokens: Value = r.json().unwrap();
    assert_eq!(tokens["token_type"], "Bearer");
    assert_eq!(tokens["expires_in"], 3600);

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
    assert_eq!(trade(&code, VERIFIER).status(), 400, "a code is used once");
    let r = s.post_form("/token", &[("grant_type", "password")]);
    assert_eq!(
        r.json::<Value>().unwrap()["error"],
        "unsupported_grant_type"
    );
}

/// A live code is traded only by its own app, to its own address, with its own verifier, and a
/// wrong try uses it up. Another resource is refused before the code is looked at.
#[test]
fn a_live_code_is_not_traded_for_another_app_redirect_verifier_or_resource() {
    let h = gardened();
    let mut s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    let client = s.client(CALLBACK);
    let other = s.client(CALLBACK);
    let resource = format!("{PUBLIC}/mcp");
    let other_verifier = VERIFIER.replace('a', "b");
    let elsewhere = "https://elsewhere.example/mcp";
    for (field, wrong) in [
        ("code_verifier", other_verifier.as_str()),
        ("client_id", other.as_str()),
        ("redirect_uri", "https://elsewhere.example/callback"),
        ("resource", elsewhere),
    ] {
        let code = s.code();
        let code = s.allow(&client, &code);
        let right = [
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("redirect_uri", CALLBACK),
            ("client_id", client.as_str()),
            ("code_verifier", VERIFIER),
            ("resource", resource.as_str()),
        ];
        let asked = right.map(|(k, v)| (k, if k == field { wrong } else { v }));
        let r = s.post_form("/token", &asked);
        assert_eq!(r.status(), 400, "{field}");
        let used_up = field != "resource";
        let error = if used_up {
            "invalid_grant"
        } else {
            "invalid_target"
        };
        assert_eq!(r.json::<Value>().unwrap()["error"], error, "{field}");
        let status = s.post_form("/token", &right).status();
        assert_eq!(status, if used_up { 400 } else { 200 }, "{field}");
    }
}

/// Junk at /token cannot use up a signed-in app's refresh, which has twenty a minute of its own.
#[test]
fn a_live_refresh_token_is_served_past_the_token_limit_and_has_its_own() {
    let h = gardened();
    let mut s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    let (one, mut token) = s.signed_in();
    let (other, others) = s.signed_in();
    let refresh = |client: &str, token: &str| {
        let asked = [
            ("grant_type", "refresh_token"),
            ("refresh_token", token),
            ("client_id", client),
        ];
        s.post_form("/token", &asked)
    };
    for _ in 0..20 {
        assert_eq!(refresh(&one, "junk").status(), 400);
    }
    assert_eq!(refresh(&one, "junk").status(), 429);
    // Nor does a live token beside another grant get past it.
    let beside = [
        ("grant_type", "authorization_code"),
        ("refresh_token", token.as_str()),
    ];
    assert_eq!(s.post_form("/token", &beside).status(), 429);
    for n in 0..20 {
        let r = refresh(&one, &token);
        assert_eq!(r.status(), 200, "refresh {n}");
        let tokens: Value = r.json().unwrap();
        token = tokens["refresh_token"].as_str().unwrap().to_string();
    }
    let r = refresh(&one, &token);
    assert_eq!(r.status(), 429);
    assert!(r.headers().contains_key("retry-after"));
    assert_eq!(refresh(&other, &others).status(), 200, "each has its own");
}

/// A name an app gives is shown as it reads: nothing in it turns the line around or hides in it,
/// and one with nothing left to show is called an app.
#[test]
fn an_apps_name_shows_only_what_can_be_read() {
    let h = gardened();
    let s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    let unseen = "\u{ad}\u{61c}\u{200b}\u{200f}\u{202a}\u{202e}\u{2060}\u{2066}\u{2069}\u{206f}\u{feff}\u{34f}\u{115f}\u{1160}\u{180e}\u{2800}\u{3164}\u{ffa0}\u{e0000}\u{e0041}\u{e007f}\u{fff0}\u{fff8}\u{1bca0}\u{1bca3}\u{1d173}\u{1d17a}\u{e0080}\u{e00ff}\u{e01f0}\u{e0fff}";
    let alone = [
        "\u{34f}",
        "\u{180e}",
        "\u{2800}",
        "\u{3164}",
        "\u{e0041}",
        "\u{e007f}",
        "\u{17b4}",
        "\u{180b}",
        "\u{180f}",
        "\u{fe0f}",
        "\u{e0100}",
        "\u{1d173}",
    ];
    let padded = format!("{}Claude", " ".repeat(60));
    for (given, shown) in alone.map(|c| (c.to_string(), "an app")).into_iter().chain([
        (format!("Cl{unseen}aude"), "Claude"),
        (String::new(), "an app"),
        ("   ".into(), "an app"),
        (unseen.to_string(), "an app"),
        ("  Claude ".into(), "Claude"),
        (padded, "Claude"),
    ]) {
        let app = json!({"client_name": given, "redirect_uris": [CALLBACK]});
        let r = (s.http.post(format!("{}/register", s.local)))
            .json(&app)
            .send()
            .unwrap();
        let said = r.json::<Value>().unwrap();
        assert_eq!(said["client_name"], shown, "{given:?}");
        let page = s.page(said["client_id"].as_str().unwrap()).text().unwrap();
        let heading = format!("<h1>Let {shown} reach your brain?</h1>");
        assert!(page.contains(&heading), "{page}");
    }
}

/// A form sends a line break back changed, so a state that holds one is refused on the page
/// rather than returned as another (RFC 6749, A.5, has a state printable).
#[test]
fn a_state_that_could_not_go_back_unchanged_is_refused() {
    let h = gardened();
    let s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    let client = s.client(CALLBACK);
    for state in ["a\nb", "a\rb", "a\u{0}b", "a\u{7f}b"] {
        let mut q = asked(&client).to_vec();
        q.retain(|(k, _)| *k != "state");
        q.push(("state", state.into()));
        let query = form_urlencoded::Serializer::new(String::new())
            .extend_pairs(&q)
            .finish();
        assert_eq!(
            s.get(&format!("/authorize?{query}")).status(),
            400,
            "{state:?}"
        );
        q.push(("answer", "deny".into()));
        let r = s.post_form("/authorize", &q);
        assert_eq!(r.status(), 400, "{state:?}");
        assert!(r.headers().get("location").is_none());
    }
    // Bytes that are no UTF-8 would go back as the replacement character.
    let mut q = asked(&client).to_vec();
    q.retain(|(k, _)| *k != "state");
    let query = form_urlencoded::Serializer::new(String::new())
        .extend_pairs(&q)
        .finish();
    let query = format!("{query}&state=a%FFb");
    assert_eq!(s.get(&format!("/authorize?{query}")).status(), 400);
    let r = (s.http.post(format!("{}/authorize", s.local)))
        .header("content-type", "application/x-www-form-urlencoded")
        .body(format!("{query}&answer=deny"))
        .send()
        .unwrap();
    assert_eq!(r.status(), 400);
    assert!(r.headers().get("location").is_none());
}

/// A browser's Origin names no default port, so a redirect allowed with `:443` written is the same
/// app's.
#[test]
fn a_default_port_written_in_an_allowed_redirect_does_not_turn_its_app_away() {
    let h = gardened();
    let app = "https://app.example:443/oauth/callback";
    let s = Serving::start(&h, &["--url", PUBLIC, "--allow-redirect", app], &[], READY);
    let r = s
        .http
        .get(format!("{}/.well-known/oauth-protected-resource", s.local))
        .header("origin", "https://app.example")
        .send()
        .unwrap();
    assert_eq!(r.status(), 200);
}

/// Another app's allowed redirect is not this app's: each is sent back only to what it registered.
#[test]
fn an_app_is_sent_back_only_to_its_own_redirect() {
    let h = gardened();
    let other = "https://app.example/oauth/callback";
    let args = ["--url", PUBLIC, "--allow-redirect", other];
    let s = Serving::start(&h, &args, &[], READY);
    let client = s.client(other);
    let mut allowed = asked(&client).to_vec();
    allowed.extend([("pairing_code", s.code()), ("answer", "allow".into())]);
    let r = s.post_form("/authorize", &allowed);
    assert_eq!(r.status(), 400);
    assert!(r.headers().get("location").is_none());
}

/// An app brain does not know gets nothing, and the code on screen is not used up by it.
#[test]
fn an_unregistered_app_is_refused() {
    let h = gardened();
    let mut s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    let code = s.code();
    let mut allowed = asked("nobody").to_vec();
    allowed.extend([("pairing_code", code.clone()), ("answer", "allow".into())]);
    let r = s.post_form("/authorize", &allowed);
    assert_eq!(r.status(), 400);
    assert!(r.headers().get("location").is_none());
    let client = s.client(CALLBACK);
    s.allow(&client, &code);
}

#[test]
fn a_registration_is_json_and_its_name_is_cut() {
    let h = gardened();
    let s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    let at = format!("{}/register", s.local);
    let r = s.http.post(&at).body("not json").send().unwrap();
    assert_eq!(r.status(), 400);
    assert_eq!(
        r.json::<Value>().unwrap()["error"],
        "invalid_client_metadata"
    );
    for body in ["[]", "5", "null"] {
        let r = s.http.post(&at).body(body).send().unwrap();
        assert_eq!(r.status(), 400, "{body}");
        assert_eq!(
            r.json::<Value>().unwrap()["error"],
            "invalid_client_metadata",
            "{body}"
        );
    }
    let twice = json!({"redirect_uris": [CALLBACK, CALLBACK]});
    let said: Value = (s.http.post(&at).json(&twice).send().unwrap())
        .json()
        .unwrap();
    assert_eq!(said["redirect_uris"], json!([CALLBACK]));
    assert_eq!(
        said["grant_types"],
        json!(["authorization_code", "refresh_token"])
    );
    assert_eq!(said["response_types"], json!(["code"]));
    assert_eq!(said["token_endpoint_auth_method"], "none");
    let name = format!("\u{7}{}b", "a".repeat(60));
    let app = json!({"client_name": name, "redirect_uris": [CALLBACK]});
    let r = s.http.post(&at).json(&app).send().unwrap();
    assert_eq!(r.status(), 201);
    assert_eq!(r.json::<Value>().unwrap()["client_name"], "a".repeat(60));
}

/// A second value cannot slip past what the first is checked for (RFC 6749, 3.2).
#[test]
fn a_parameter_given_twice_is_refused() {
    let h = gardened();
    let s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    let client = s.client(CALLBACK);
    let mut allowed: Vec<_> = asked(&client).to_vec();
    allowed.retain(|(k, _)| *k != "resource");
    allowed.extend([
        ("resource", "https://elsewhere.example/mcp".into()),
        ("resource", "x".into()),
        ("pairing_code", s.code()),
        ("answer", "allow".into()),
    ]);
    let r = s.post_form("/authorize", &allowed);
    assert_eq!(r.status(), 400);
    assert!(r.headers().get("location").is_none());
    let mut twice = asked(&client).to_vec();
    twice.push(("state", "another".into()));
    let query = form_urlencoded::Serializer::new(String::new())
        .extend_pairs(twice)
        .finish();
    assert_eq!(s.get(&format!("/authorize?{query}")).status(), 400);
}

/// The code on screen is one that works: past its life a new one is printed, unasked.
#[test]
fn a_pairing_code_left_past_its_life_is_replaced_on_screen() {
    let h = gardened();
    let env = [("BRAIN_TEST_REMOTE_PAIRING_MS", "1000")];
    let mut s = Serving::start(&h, &["--url", PUBLIC], &env, READY);
    let first = s.code();
    s.wait_for("The pairing code ran out.");
    s.wait_for("Pairing code for the next app: ");
    assert_ne!(s.code(), first);
}

/// A terminal that closed takes no sign-in with it: what cannot be printed is dropped.
#[test]
fn a_sign_in_is_answered_with_the_screen_closed() {
    let h = gardened();
    let mut brain = Reaped(
        h.command()
            .args(["remote", "on", "--url", PUBLIC, "--port", "0"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let (said, out) = until_ready(&mut brain);
    let after = |start: &str| {
        said.lines()
            .find_map(|l| l.strip_prefix(start))
            .expect(&said)
    };
    let code = after("Pairing code to type when it asks: ")
        .trim()
        .to_string();
    let local = after("It listens on ").split_once(',').unwrap().0;
    drop(out);
    let http = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let app = json!({"redirect_uris": [CALLBACK]});
    let r = http.post(format!("{local}/register")).json(&app).send();
    let id = r.unwrap().json::<Value>().unwrap()["client_id"].clone();
    let mut allowed = asked(id.as_str().unwrap()).to_vec();
    allowed.extend([("pairing_code", code), ("answer", "allow".into())]);
    let body = form_urlencoded::Serializer::new(String::new())
        .extend_pairs(allowed)
        .finish();
    let answered = http
        .post(format!("{local}/authorize"))
        .header("content-type", "application/x-www-form-urlencoded")
        .body(body)
        .send();
    h.run(&["remote", "off"]);
    let ended = brain.0.wait().unwrap();
    assert_eq!(answered.unwrap().status(), 303);
    assert!(ended.success(), "{ended}");
}

/// The listener is this computer's alone: all of 127/8 is local on Linux, and only .1 is taken.
#[cfg(target_os = "linux")]
#[test]
fn the_listener_is_on_loopback_alone() {
    let h = gardened();
    let s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    let other = TcpStream::connect(("127.0.0.2", s.port)).unwrap_err();
    assert_eq!(other.kind(), std::io::ErrorKind::ConnectionRefused);
}

/// Killed when dropped, so a test that fails leaves no `brain` running.
struct Reaped(std::process::Child);

impl Drop for Reaped {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// What `brain` printed up to the ready line, and the rest of its output; 30 s at most.
fn until_ready(brain: &mut Reaped) -> (String, BufReader<ChildStdout>) {
    let mut out = BufReader::new(brain.0.stdout.take().unwrap());
    let (to, from) = mpsc::channel();
    std::thread::spawn(move || {
        let (mut line, mut said) = (String::new(), String::new());
        while !line.starts_with(READY) {
            line.clear();
            match out.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => said.push_str(&line),
                Err(e) => {
                    said.push_str(&format!("reading its output failed: {e}"));
                    break;
                }
            }
        }
        let _ = to.send((line.starts_with(READY), said, out));
    });
    let (ready, said, out) = from
        .recv_timeout(Duration::from_secs(30))
        .expect("no ready line in 30 s");
    assert!(ready, "{said}");
    (said, out)
}

#[cfg(unix)]
#[test]
#[should_panic(expected = "reading its output failed")]
fn output_that_cannot_be_read_is_said() {
    let mut brain = Reaped(
        std::process::Command::new("printf")
            .arg("\\377")
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    until_ready(&mut brain);
}

/// What the tunnel forwards to is said, a port the system picked included.
#[test]
fn the_port_brain_listens_on_is_said() {
    let h = gardened();
    let mut brain = Reaped(
        h.command()
            .args(["remote", "on", "--url", PUBLIC, "--port", "0"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let (said, _out) = until_ready(&mut brain);
    let at = said
        .lines()
        .find_map(|l| l.strip_prefix("It listens on http://127.0.0.1:"));
    let port = at.and_then(|rest| rest.split_once(',')?.0.parse::<u16>().ok());
    let answered = port.map(|port| {
        let client = Client::builder().no_proxy().build().unwrap();
        let url = format!("http://127.0.0.1:{port}/.well-known/oauth-protected-resource");
        client.get(url).send().unwrap().status()
    });
    h.run(&["remote", "off"]);
    assert!(brain.0.wait().unwrap().success());
    assert_eq!(answered.map(|s| s.as_u16()), Some(200), "{said}");
}

/// Whatever read its output may be gone by the time it stops.
#[test]
fn an_output_closed_while_it_serves_does_not_fail_the_stop() {
    let h = gardened();
    let mut brain = Reaped(
        h.command()
            .args(["remote", "on", "--url", PUBLIC, "--port", "0"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let (_, out) = until_ready(&mut brain);
    drop(out);
    h.run(&["remote", "off"]);
    let ended = brain.0.wait().unwrap();
    assert!(ended.success(), "{ended}");
}

/// A stop left by a server that was killed, or by an `off` that gave up, is not the next one's.
#[test]
fn a_stop_left_behind_does_not_stop_the_next_on() {
    let h = gardened();
    let data = h.home.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("remote.stop"), "stop\n").unwrap();
    let s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    // Several of the server's looks for a stop.
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(s.get("/.well-known/oauth-protected-resource").status(), 200);
}

/// HTTP/1.1 names the host in a header; one that does not is not taken on its request line's word.
#[test]
fn a_request_with_no_host_header_is_refused() {
    let h = gardened();
    let s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    for target in ["", "http://brain.example", "http://localhost"] {
        let raw = format!(
            "GET {target}/.well-known/oauth-protected-resource HTTP/1.1\r\nconnection: close\r\n\r\n"
        );
        let back = s.raw(&raw, Duration::from_secs(10));
        assert!(back.starts_with("HTTP/1.1 403"), "{target}: {back}");
    }
}

/// Ctrl-C, one of the two stops the command names, ends it in order.
#[cfg(unix)]
#[test]
fn ctrl_c_ends_it_and_says_so() {
    let h = gardened();
    let mut s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    // Answered once it serves, which is when it listens for the signal.
    assert_eq!(s.get("/.well-known/oauth-protected-resource").status(), 200);
    s.signal("INT");
    s.wait_for("brain is no longer reachable remotely.");
    assert!(s.child.wait().unwrap().success());
}

#[test]
fn with_nothing_running_off_says_so_and_a_bare_remote_is_status() {
    let h = gardened();
    assert_eq!(
        h.run(&["remote", "off"]).trim(),
        "brain was not reachable remotely."
    );
    assert_eq!(
        h.run(&["remote"]).trim(),
        "brain is not reachable remotely."
    );
}

/// A server that holds its lock and never lets go is not waited on for ever.
#[test]
fn off_gives_up_on_a_server_that_does_not_stop() {
    let h = gardened();
    let data = h.home.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let _held = brain_platform::fs::Lock::try_acquire(&data.join("remote.lock"))
        .unwrap()
        .unwrap();
    let started = Instant::now();
    let out = h.brain().args(["remote", "off"]).output().unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("did not stop within 10 seconds"), "{err}");
    assert!(started.elapsed() >= Duration::from_secs(10));
}

/// An `on` that has just taken the lock removes a stop it finds, so `off` says it again.
#[test]
fn off_asks_again_where_its_stop_was_removed() {
    let h = gardened();
    let data = h.home.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let held = brain_platform::fs::Lock::try_acquire(&data.join("remote.lock"))
        .unwrap()
        .unwrap();
    let mut off = Reaped(h.command().args(["remote", "off"]).spawn().unwrap());
    let stop = data.join("remote.stop");
    let written = || {
        let until = Instant::now() + Duration::from_secs(5);
        while !stop.is_file() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        stop.is_file()
    };
    assert!(written());
    // Written once: a stop that is there is left alone.
    let first = std::fs::metadata(&stop).unwrap().modified().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(std::fs::metadata(&stop).unwrap().modified().unwrap(), first);
    std::fs::remove_file(&stop).unwrap();
    assert!(written(), "not asked again");
    drop(held);
    assert!(off.0.wait().unwrap().success());
}

#[test]
fn a_body_that_is_cut_off_is_a_bad_request() {
    let h = gardened();
    let s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    let back = s.raw(
        "POST /elsewhere HTTP/1.1\r\nhost: 127.0.0.1\r\ntransfer-encoding: chunked\r\n\r\nnot-a-size\r\n",
        Duration::from_secs(10),
    );
    assert!(back.starts_with("HTTP/1.1 400"), "{back}");
    assert!(back.contains("the request was cut off"), "{back}");
}

#[test]
fn a_port_that_is_taken_is_named() {
    let h = gardened();
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port().to_string();
    let out = h
        .brain()
        .args(["remote", "on", "--url", PUBLIC, "--port", &port])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains(&format!("listening on 127.0.0.1:{port}")),
        "{err}"
    );
}

/// Junk at /token cannot use up the trade of a new sign-in, whose code lasts a minute. A code
/// once used is junk again.
#[test]
fn a_live_code_is_traded_past_the_token_limit() {
    let h = gardened();
    let mut s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    let junk = [("grant_type", "authorization_code"), ("code", "junk")];
    for _ in 0..20 {
        assert_eq!(s.post_form("/token", &junk).status(), 400);
    }
    assert_eq!(s.post_form("/token", &junk).status(), 429);
    let client = s.client(CALLBACK);
    let code = s.code();
    let code = s.allow(&client, &code);
    let trade = [
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("redirect_uri", CALLBACK),
        ("client_id", client.as_str()),
        ("code_verifier", VERIFIER),
        ("resource", "https://brain.example/mcp"),
    ];
    assert_eq!(s.post_form("/token", &trade).status(), 200);
    assert_eq!(s.post_form("/token", &trade).status(), 429);
}

/// The token endpoint reads no request that repeats a parameter either.
#[test]
fn a_token_request_with_a_parameter_given_twice_is_refused() {
    let h = gardened();
    let s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    let asked = [("grant_type", "password"), ("grant_type", "refresh_token")];
    let r = s.post_form("/token", &asked);
    assert_eq!(r.status(), 400);
    assert_eq!(r.json::<Value>().unwrap()["error"], "invalid_request");
    let (client, token) = ("an-app", "a-token");
    let asked_of_two = [
        ("grant_type", "refresh_token"),
        ("refresh_token", token),
        ("client_id", client),
        ("resource", "https://brain.example/mcp"),
        ("resource", "https://elsewhere.example/mcp"),
    ];
    let r = s.post_form("/token", &asked_of_two);
    assert_eq!(r.json::<Value>().unwrap()["error"], "invalid_request");
    // Counted as the step's, so a flood of them is limited like any other.
    for _ in 2..20 {
        assert_eq!(s.post_form("/token", &asked).status(), 400);
    }
    assert_eq!(s.post_form("/token", &asked).status(), 429);
}

#[test]
fn a_token_request_short_of_a_parameter_is_an_invalid_request() {
    let h = gardened();
    let s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    let code = [
        ("grant_type", "authorization_code"),
        ("code", "a-code"),
        ("redirect_uri", CALLBACK),
        ("client_id", "an-app"),
        ("code_verifier", VERIFIER),
    ];
    let refresh = [
        ("grant_type", "refresh_token"),
        ("refresh_token", "a-token"),
        ("client_id", "an-app"),
    ];
    let error = |asked: &[(&str, &str)]| {
        let r = s.post_form("/token", asked);
        assert_eq!(r.status(), 400);
        r.json::<Value>().unwrap()["error"].clone()
    };
    for whole in [&code[..], &refresh[..]] {
        assert_eq!(error(whole), "invalid_grant");
        for left_out in 0..whole.len() {
            let mut short = whole.to_vec();
            let (name, _) = short.remove(left_out);
            assert_eq!(error(&short), "invalid_request", "without {name}");
        }
    }
}

/// The app's own copy of a token a thief has traded ends the sign-in, however much junk has
/// used up the limit it would be counted against.
#[test]
fn a_traded_token_ends_its_sign_in_past_a_used_up_limit() {
    let h = gardened();
    let mut s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    let (client, stolen) = s.signed_in();
    let refresh = |token: &str| {
        let asked = [
            ("grant_type", "refresh_token"),
            ("refresh_token", token),
            ("client_id", client.as_str()),
        ];
        s.post_form("/token", &asked)
    };
    let thiefs: Value = refresh(&stolen).json().unwrap();
    let thiefs = thiefs["refresh_token"].as_str().unwrap();
    for _ in 0..20 {
        assert_eq!(refresh("junk").status(), 400);
    }
    assert_eq!(refresh(&stolen).status(), 429);
    // Ended: the thief's token is no sign-in's now, so it is counted with the junk.
    assert_eq!(refresh(thiefs).status(), 429);
}

/// A code shown again ends its sign-in ahead of the limit, so no flood keeps a stolen one alive.
#[test]
fn a_code_shown_again_ends_its_sign_in_past_a_used_up_limit() {
    let h = gardened();
    let mut s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    let client = s.client(CALLBACK);
    let code = s.code();
    let code = s.allow(&client, &code);
    let resource = format!("{PUBLIC}/mcp");
    let trade = [
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("redirect_uri", CALLBACK),
        ("client_id", client.as_str()),
        ("code_verifier", VERIFIER),
        ("resource", resource.as_str()),
    ];
    let first: Value = s.post_form("/token", &trade).json().unwrap();
    let refresh = first["refresh_token"].as_str().unwrap();
    for _ in 0..20 {
        let junk = s.post_form("/token", &[("grant_type", "x")]);
        assert_eq!(junk.status(), 400);
    }
    assert_eq!(s.post_form("/token", &trade).status(), 429);
    let again = s.post_form(
        "/token",
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh),
            ("client_id", client.as_str()),
        ],
    );
    // Ended: its token is no sign-in's now, so it is counted with the junk.
    assert_eq!(again.status(), 429);
}
