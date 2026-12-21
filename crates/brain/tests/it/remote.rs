//! `brain remote`: a web chat app signs in with the pairing code shown on the person's screen,
//! reaches only the reading tools unless saving was turned on, and loses its way in when the
//! person turns it off.

use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::process::{Child, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use reqwest::blocking::{Client, Response};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::Home;
use super::mcp::indexed;

const PUBLIC: &str = "https://brain.example";
const CALLBACK: &str = "https://claude.ai/api/mcp/auth_callback";
const VERIFIER: &str = "a-verifier-of-forty-three-or-more-characters.~_";

/// A `brain remote on` running in the background, and what it printed.
struct Serving {
    child: Child,
    lines: mpsc::Receiver<String>,
    said: Vec<String>,
    local: String,
    http: Client,
}

impl Serving {
    fn start(h: &Home, args: &[&str], env: &[(&str, &str)]) -> Serving {
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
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
            local: format!("http://127.0.0.1:{port}"),
            http: Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(30))
                .build()
                .unwrap(),
        };
        s.wait_for("Pairing code to type when it asks: ");
        s
    }

    /// The first line printed from now on that starts with `start`, without it.
    fn wait_for(&mut self, start: &str) -> String {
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
                    let mut err = String::new();
                    if let Some(mut e) = self.child.stderr.take() {
                        let _ = std::io::Read::read_to_string(&mut e, &mut err);
                    }
                    panic!("no {start:?} in {:?}; stderr: {err}", self.said);
                }
            }
        }
    }

    fn code(&self) -> String {
        let line = self
            .said
            .iter()
            .rev()
            .find_map(|l| {
                l.strip_prefix("Pairing code to type when it asks: ")
                    .or_else(|| l.strip_prefix("Pairing code for the next app: "))
            })
            .expect("a pairing code was shown");
        line.to_string()
    }

    fn get(&self, path: &str) -> Response {
        self.http
            .get(format!("{}{path}", self.local))
            .send()
            .unwrap()
    }

    fn post_form(&self, path: &str, pairs: &[(&str, &str)]) -> Response {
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

    fn register(&self, redirect: &str) -> Response {
        self.http
            .post(format!("{}/register", self.local))
            .json(&json!({"client_name": "Claude", "redirect_uris": [redirect]}))
            .send()
            .unwrap()
    }

    /// Signs in as claude.ai does, typing the code on screen; the tokens.
    fn sign_in(&mut self) -> Value {
        let client = self.register(CALLBACK).json::<Value>().unwrap()["client_id"]
            .as_str()
            .unwrap()
            .to_string();
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(VERIFIER.as_bytes()));
        let asked = [
            ("response_type", "code"),
            ("client_id", client.as_str()),
            ("redirect_uri", CALLBACK),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
            ("state", "the-apps-state"),
            ("resource", "https://brain.example/mcp"),
        ];
        let code = self.code();
        let mut allowed = asked.to_vec();
        allowed.extend([("pairing_code", code.as_str()), ("answer", "allow")]);
        let r = self.post_form("/authorize", &allowed);
        assert_eq!(r.status(), 303);
        let back = location_query(&r);
        // The code just used is gone, and the next is on the person's screen.
        self.wait_for("Pairing code for the next app: ");
        let r = self.post_form(
            "/token",
            &[
                ("grant_type", "authorization_code"),
                ("code", &back["code"]),
                ("redirect_uri", CALLBACK),
                ("client_id", &client),
                ("code_verifier", VERIFIER),
                ("resource", "https://brain.example/mcp"),
            ],
        );
        assert_eq!(r.status(), 200);
        let mut tokens: Value = r.json().unwrap();
        tokens["client_id"] = json!(client);
        tokens
    }

    /// One JSON-RPC request to `/mcp` with `token`, as a 2025-11-25 client sends it.
    fn rpc(&self, token: &str, method: &str, params: Value) -> Value {
        self.rpc_as(token, "2025-11-25", method, params)
    }

    /// One JSON-RPC request to `/mcp` with `token`, in protocol `version`, with the headers the
    /// 2026-07-28 transport asks for, which older servers ignore.
    fn rpc_as(&self, token: &str, version: &str, method: &str, params: Value) -> Value {
        let mut req = self
            .http
            .post(format!("{}/mcp", self.local))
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
        let status = r.status();
        let text = r.text().unwrap();
        assert_eq!(status, 200, "{method}: {text}");
        // An event stream carries the reply on its data line.
        let body = text
            .lines()
            .find_map(|l| l.strip_prefix("data: "))
            .unwrap_or(&text);
        serde_json::from_str(body).unwrap()
    }

    fn tools(&self, token: &str) -> Vec<String> {
        self.rpc(
            token,
            "initialize",
            json!({
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "test", "version": "1"},
            }),
        );
        let listed = self.rpc(token, "tools/list", json!({}));
        let mut names: Vec<String> = listed["result"]["tools"]
            .as_array()
            .unwrap_or_else(|| panic!("{listed}"))
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect();
        names.sort();
        names
    }

    fn stopped_within(&mut self, wait: Duration) -> bool {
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

fn location_query(r: &Response) -> std::collections::HashMap<String, String> {
    let at = r.headers()["location"].to_str().unwrap();
    let (to, query) = at.split_once('?').unwrap();
    assert_eq!(to, CALLBACK);
    form_urlencoded::parse(query.as_bytes())
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn watered() -> Home {
    indexed(&[(
        "garden.md",
        "---\ndate: 2026-12-01\n---\n# Tomato watering\n\nThe tomatoes get 4000 millilitres a week.\n",
    )])
}

#[test]
fn a_web_chat_app_signs_in_with_the_pairing_code_and_only_reads() {
    let h = watered();
    let mut s = Serving::start(&h, &["--url", PUBLIC], &[]);
    assert!(
        s.said
            .iter()
            .any(|l| l == "brain is reachable at https://brain.example/mcp"),
        "{:?}",
        s.said
    );

    // No token: the way to sign in, and nothing else.
    let r = s.get("/mcp");
    assert_eq!(r.status(), 401);
    let asks = r.headers()["www-authenticate"].to_str().unwrap();
    assert!(
        asks.contains(
            "resource_metadata=\"https://brain.example/.well-known/oauth-protected-resource/mcp\""
        ),
        "{asks}"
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

    // A sign-in can only be sent back to an app the person allowed.
    let r = s.register("https://attacker.example/callback");
    assert_eq!(r.status(), 400);
    assert_eq!(r.json::<Value>().unwrap()["error"], "invalid_redirect_uri");

    // A wrong pairing code gives nothing.
    let client = s.register(CALLBACK).json::<Value>().unwrap()["client_id"]
        .as_str()
        .unwrap()
        .to_string();
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(VERIFIER.as_bytes()));
    let asked = [
        ("response_type", "code"),
        ("client_id", client.as_str()),
        ("redirect_uri", CALLBACK),
        ("code_challenge", challenge.as_str()),
        ("code_challenge_method", "S256"),
        ("state", "s1"),
    ];
    let query = form_urlencoded::Serializer::new(String::new())
        .extend_pairs(asked)
        .finish();
    let page = s.get(&format!("/authorize?{query}"));
    assert_eq!(page.status(), 200);
    assert_eq!(page.headers()["x-frame-options"], "DENY");
    let page = page.text().unwrap();
    assert!(page.contains("Let Claude reach your brain?"), "{page}");
    assert!(page.contains("https://claude.ai"), "{page}");
    assert!(page.contains("It cannot change anything"), "{page}");
    let mut wrong = asked.to_vec();
    wrong.extend([("pairing_code", "AAAA-AAAA"), ("answer", "allow")]);
    let r = s.post_form("/authorize", &wrong);
    assert_eq!(r.status(), 200);
    assert!(r.text().unwrap().contains("That is not the pairing code"));
    // Deny goes back to the app with nothing.
    let mut denied = asked.to_vec();
    denied.push(("answer", "deny"));
    let back = location_query(&s.post_form("/authorize", &denied));
    assert_eq!(back["error"], "access_denied");
    assert!(!back.contains_key("code"));

    let tokens = s.sign_in();
    let access = tokens["access_token"].as_str().unwrap();
    assert_eq!(tokens["token_type"], "Bearer");

    // Reading only: the three reading tools are all it lists, and a note is found.
    assert_eq!(
        s.tools(access),
        ["due", "search_company", "search_my_brain"]
    );
    let found = s.rpc(
        access,
        "tools/call",
        json!({"name": "search_my_brain", "arguments": {"query": "tomato watering"}}),
    );
    let text = found["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default();
    assert!(text.contains("4000 millilitres"), "{found}");
    let saved = s.rpc(
        access,
        "tools/call",
        json!({"name": "capture", "arguments": {"title": "x", "body": "y"}}),
    );
    assert!(
        saved["error"].is_object() || saved["result"]["isError"] == true,
        "{saved}"
    );

    // A refresh token is used once.
    let refresh = tokens["refresh_token"].as_str().unwrap();
    let client = tokens["client_id"].as_str().unwrap();
    let again = [
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh),
        ("client_id", client),
    ];
    assert_eq!(s.post_form("/token", &again).status(), 200);
    let r = s.post_form("/token", &again);
    assert_eq!(r.status(), 400);
    assert_eq!(r.json::<Value>().unwrap()["error"], "invalid_grant");

    // A token brain never gave is turned away the same way.
    let r = s
        .http
        .post(format!("{}/mcp", s.local))
        .bearer_auth("not-a-token")
        .body("{}")
        .send()
        .unwrap();
    assert_eq!(r.status(), 401);

    let status = h.run(&["remote", "status"]);
    assert!(status.contains("is reachable remotely"), "{status}");
    let off = h.run(&["remote", "off"]);
    assert!(
        off.contains("every app signed in to it is signed out"),
        "{off}"
    );
    assert!(s.stopped_within(Duration::from_secs(5)));
    let status = h.run(&["remote", "status"]);
    assert!(status.contains("is not reachable remotely"), "{status}");
}

#[test]
fn saving_is_served_only_once_turned_on() {
    let h = watered();
    let mut s = Serving::start(&h, &["--url", PUBLIC, "--writes"], &[]);
    let tokens = s.sign_in();
    assert_eq!(
        s.tools(tokens["access_token"].as_str().unwrap()),
        [
            "capture",
            "correct",
            "due",
            "search_company",
            "search_my_brain"
        ]
    );
}

/// Claude asks `server/discover` first and keeps no session, as the 2026-07-28 protocol has it.
#[test]
fn the_newest_protocol_is_answered_without_a_session() {
    let h = watered();
    let mut s = Serving::start(&h, &["--url", PUBLIC], &[]);
    let tokens = s.sign_in();
    let access = tokens["access_token"].as_str().unwrap();
    let meta = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": {"name": "test", "version": "1"},
        "io.modelcontextprotocol/clientCapabilities": {},
    });
    let found = s.rpc_as(
        access,
        "2026-07-28",
        "server/discover",
        json!({"_meta": meta}),
    );
    let versions = &found["result"]["supportedVersions"];
    assert!(
        versions
            .as_array()
            .is_some_and(|v| v.contains(&json!("2026-07-28"))),
        "{found}"
    );
    let listed = s.rpc_as(access, "2026-07-28", "tools/list", json!({"_meta": meta}));
    assert_eq!(
        listed["result"]["tools"].as_array().map(Vec::len),
        Some(3),
        "{listed}"
    );
}

#[test]
fn a_code_is_used_once_and_only_with_its_verifier() {
    let h = watered();
    let s = Serving::start(&h, &["--url", PUBLIC], &[]);
    let client = s.register(CALLBACK).json::<Value>().unwrap()["client_id"]
        .as_str()
        .unwrap()
        .to_string();
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(VERIFIER.as_bytes()));
    let code = s.code();
    let r = s.post_form(
        "/authorize",
        &[
            ("response_type", "code"),
            ("client_id", &client),
            ("redirect_uri", CALLBACK),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("pairing_code", &code),
            ("answer", "allow"),
        ],
    );
    let back = location_query(&r);
    assert_eq!(back["iss"], PUBLIC);
    let exchange = |verifier: &str| {
        s.post_form(
            "/token",
            &[
                ("grant_type", "authorization_code"),
                ("code", &back["code"]),
                ("redirect_uri", CALLBACK),
                ("client_id", &client),
                ("code_verifier", verifier),
            ],
        )
    };
    let r = exchange("another-verifier-of-forty-three-characters-x");
    assert_eq!(r.status(), 400);
    // The wrong verifier used the code up.
    assert_eq!(exchange(VERIFIER).status(), 400);
}

#[test]
fn the_address_must_be_https_on_port_443() {
    let h = watered();
    for url in [
        "http://brain.example",
        "https://brain.example:8443",
        "https://brain.example/mcp",
    ] {
        let out = h
            .brain()
            .args(["remote", "on", "--url", url])
            .output()
            .unwrap();
        assert!(!out.status.success(), "{url}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("https://"),
            "{url}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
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

/// A stand-in `tailscale` that answers as one signed in, and keeps what it was asked.
#[cfg(unix)]
fn fake_tailscale(h: &Home) -> (std::path::PathBuf, std::path::PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let log = h.user.path().join("tailscale.log");
    let bin = h.user.path().join("tailscale");
    std::fs::write(
        &bin,
        format!(
            "#!/bin/sh\necho \"$*\" >> '{}'\ncase \"$*\" in\n  'status --json') echo '{{\"Self\":{{\"DNSName\":\"mac.tail1.ts.net.\"}}}}' ;;\n  'funnel status --json') echo '{{}}' ;;\nesac\n",
            log.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    (bin, log)
}

#[cfg(unix)]
#[test]
fn tailscale_funnel_is_turned_on_and_off_with_it() {
    let h = watered();
    let (bin, log) = fake_tailscale(&h);
    let bin = bin.to_str().unwrap().to_string();
    let mut s = Serving::start(&h, &["--tailscale"], &[("BRAIN_TAILSCALE", &bin)]);
    assert!(
        s.said
            .iter()
            .any(|l| l == "brain is reachable at https://mac.tail1.ts.net/mcp"),
        "{:?}",
        s.said
    );
    let port = s.local.rsplit(':').next().unwrap().to_string();
    let asked = std::fs::read_to_string(&log).unwrap();
    assert!(asked.contains(&format!("funnel --bg {port}")), "{asked}");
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
}

#[cfg(unix)]
#[test]
fn a_funnel_already_serving_is_left_alone() {
    use std::os::unix::fs::PermissionsExt;
    let h = watered();
    let bin = h.user.path().join("tailscale");
    std::fs::write(
        &bin,
        "#!/bin/sh\ncase \"$*\" in\n  'status --json') echo '{\"Self\":{\"DNSName\":\"mac.tail1.ts.net.\"}}' ;;\n  'funnel status --json') echo '{\"Web\":{\"mac.tail1.ts.net:443\":{}}}' ;;\n  *) echo \"unexpected $*\" >&2; exit 3 ;;\nesac\n",
    )
    .unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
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
}
