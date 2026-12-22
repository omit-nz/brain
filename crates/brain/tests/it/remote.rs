//! `brain remote`: served on this computer alone, to the public address the person's own tunnel
//! carries, and stopped by `brain remote off`.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use reqwest::blocking::{Client, Response};
use serde_json::{Value, json};

use super::Home;

const PUBLIC: &str = "https://brain.example";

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

    #[cfg(unix)]
    pub(crate) fn signal(&self, name: &str) {
        let kill = std::process::Command::new("kill")
            .args([format!("-{name}"), self.child.id().to_string()])
            .status();
        assert!(kill.unwrap().success());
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
        .post(format!("{}/register", s.local))
        .body(vec![b'a'; 16 * 1024 + 1])
        .send()
        .unwrap();
    assert_eq!(r.status(), 413);
    let r = s
        .http
        .post(format!("{}/register", s.local))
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
