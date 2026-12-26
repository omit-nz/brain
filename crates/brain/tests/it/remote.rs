//! `brain remote`: served on this computer alone, to the public address the person's own tunnel
//! carries, and stopped by `brain remote off`.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, ChildStdout, Stdio};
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
    /// Started with `args` after `remote on --port 0`, waiting for `ready`.
    pub(crate) fn start(h: &Home, args: &[&str], env: &[(&str, &str)], ready: &str) -> Serving {
        let mut child = h
            .command()
            .args(["remote", "on", "--port", "0"])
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
        // Read off the wire: a client drops a HEAD's body unseen. The headers are the GET's.
        let sent = |method: &str| {
            let ask =
                format!("{method} {path} HTTP/1.1\r\nhost: 127.0.0.1\r\nconnection: close\r\n\r\n");
            let back = s.raw(&ask, Duration::from_secs(10));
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

#[test]
fn a_body_declared_past_the_cap_is_refused_before_it_is_read() {
    let h = gardened();
    let s = Serving::start(&h, &["--url", PUBLIC], &[], READY);
    let head = "POST /register HTTP/1.1\r\nhost: 127.0.0.1\r\ncontent-length: 1000000\r\nexpect: 100-continue\r\n\r\n";
    let back = s.raw(head, Duration::from_secs(5));
    assert!(back.starts_with("HTTP/1.1 413"), "{back}");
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
