//! The web host over a raw `TcpStream`, with a test view table and limits in milliseconds.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use brain::web::{BODY_CAP, Host, Limits, Response, Route, serve};

const LIVE: &str = "live-token";
const VIEW: &[u8] = b"<!doctype html><title>view</title>";

fn fast() -> Limits {
    Limits {
        header_time: Duration::from_millis(400),
        header_bytes: 1024,
        body_idle: Duration::from_millis(300),
        write_idle: Duration::from_millis(300),
        connections: 4,
        launch_body: 64,
    }
}

/// A host with a view file, a read, a change and a launch route. Gives the host and how many
/// times a change or launch handler ran.
fn host(limits: Limits) -> (Host, Arc<AtomicUsize>) {
    host_with(limits, Vec::new())
}

fn host_with(limits: Limits, more: Vec<Route>) -> (Host, Arc<AtomicUsize>) {
    let ran = Arc::new(AtomicUsize::new(0));
    let (change, launch) = (Arc::clone(&ran), Arc::clone(&ran));
    let mut routes = vec![
        Route::file("/view", "text/html", VIEW),
        Route::read("/data", || Response::ok("application/json", b"{}".to_vec())),
        Route::change("/change", move |body| {
            change.fetch_add(1, Ordering::SeqCst);
            Response::ok("text/plain", body.to_vec())
        }),
        Route::launch("/session", move |body| {
            launch.fetch_add(1, Ordering::SeqCst);
            Response::ok("text/plain", body.to_vec())
        }),
    ];
    routes.extend(more);
    let listener = brain_platform::web::listen().unwrap();
    let host = serve(listener, routes, Box::new(|t| t == LIVE), limits).unwrap();
    (host, ran)
}

fn connect(host: &Host) -> TcpStream {
    let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, host.port())).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    stream
}

/// The right Host line for `host`.
fn here(host: &Host) -> String {
    format!("Host: 127.0.0.1:{}\r\n", host.port())
}

/// Everything the server sends until it closes.
fn read_all(stream: &mut TcpStream) -> String {
    let mut out = Vec::new();
    let _ = stream.read_to_end(&mut out);
    String::from_utf8_lossy(&out).into_owned()
}

/// Sends `raw` whole and gives the answer.
fn ask(host: &Host, raw: &str) -> String {
    let mut stream = connect(host);
    stream.write_all(raw.as_bytes()).unwrap();
    read_all(&mut stream)
}

fn status(answer: &str) -> u16 {
    answer
        .split(' ')
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| panic!("no status in {answer:?}"))
}

fn body(answer: &str) -> &str {
    answer.split_once("\r\n\r\n").map_or("", |(_, b)| b)
}

fn get(host: &Host, path: &str, extra: &str) -> String {
    ask(
        host,
        &format!("GET {path} HTTP/1.1\r\n{}{extra}\r\n", here(host)),
    )
}

fn post(host: &Host, path: &str, extra: &str, payload: &str) -> String {
    ask(
        host,
        &format!(
            "POST {path} HTTP/1.1\r\n{}Content-Length: {}\r\n{extra}\r\n{payload}",
            here(host),
            payload.len()
        ),
    )
}

fn bearer() -> String {
    format!("Authorization: Bearer {LIVE}\r\n")
}

#[test]
fn a_get_with_a_body_is_refused() {
    let (host, _) = host(fast());
    assert_eq!(status(&get(&host, "/view", "")), 200);
    assert_eq!(status(&get(&host, "/view", "Content-Length: 0\r\n")), 200);
    assert_eq!(status(&get(&host, "/view", "Content-Length: 5\r\n")), 400);
}

#[test]
fn a_request_for_another_host_is_refused() {
    let (host, _) = host(fast());
    let port = host.port();
    for wrong in [
        format!("Host: localhost:{port}\r\n"),
        format!("Host: 127.0.0.1:{}\r\n", port.wrapping_add(1)),
        "Host: 127.0.0.1\r\n".to_string(),
        format!("Host: example.test:{port}\r\n"),
        String::new(),
    ] {
        let answer = ask(&host, &format!("GET /view HTTP/1.1\r\n{wrong}\r\n"));
        assert_eq!(status(&answer), 421, "{wrong}");
        assert_eq!(body(&answer), "", "{wrong}");
    }
}

#[test]
fn a_request_from_another_origin_is_refused() {
    let (host, _) = host(fast());
    let port = host.port();
    for wrong in [
        "http://evil.example".to_string(),
        format!("http://localhost:{port}"),
        format!("https://127.0.0.1:{port}"),
        "null".to_string(),
    ] {
        let answer = get(&host, "/view", &format!("Origin: {wrong}\r\n"));
        assert_eq!(status(&answer), 403, "{wrong}");
    }
    let right = format!("Origin: http://127.0.0.1:{port}\r\n");
    assert_eq!(status(&get(&host, "/view", &right)), 200);
}

#[test]
fn a_preflight_is_refused() {
    let (host, _) = host(fast());
    let answer = ask(
        &host,
        &format!(
            "OPTIONS /change HTTP/1.1\r\n{}Origin: http://127.0.0.1:{}\r\n\
             Access-Control-Request-Method: POST\r\n\r\n",
            here(&host),
            host.port()
        ),
    );
    assert_eq!(status(&answer), 403);
    assert!(!answer.to_ascii_lowercase().contains("access-control-allow"));
}

#[test]
fn a_chunked_body_is_refused() {
    let (host, ran) = host(fast());
    let answer = ask(
        &host,
        &format!(
            "POST /change HTTP/1.1\r\n{}{}Transfer-Encoding: chunked\r\n\r\n2\r\nhi\r\n0\r\n\r\n",
            here(&host),
            bearer()
        ),
    );
    assert_eq!(status(&answer), 400);
    assert_eq!(ran.load(Ordering::SeqCst), 0);
}

#[test]
fn a_repeated_host_or_length_is_refused() {
    let (host, ran) = host(fast());
    let twice_host = format!("{}{}", here(&host), here(&host));
    let answer = ask(&host, &format!("GET /view HTTP/1.1\r\n{twice_host}\r\n"));
    assert_eq!(status(&answer), 400);
    let answer = post(
        &host,
        "/change",
        &format!("{}Content-Length: 2\r\n", bearer()),
        "hi",
    );
    assert_eq!(status(&answer), 400);
    assert_eq!(ran.load(Ordering::SeqCst), 0);
}

#[test]
fn a_refused_request_is_answered_before_its_body() {
    let (host, ran) = host(fast());
    // Headers alone, with a body promised that never comes: each is answered from the headers.
    for (path, extra, length, expected) in [
        ("/change", String::new(), 100, 401),
        ("/change", bearer(), BODY_CAP + 1, 413),
        ("/view", String::new(), 0, 405),
        ("/session", String::new(), 65, 413),
    ] {
        let mut stream = connect(&host);
        let head = format!(
            "POST {path} HTTP/1.1\r\n{}Content-Length: {length}\r\n{extra}\r\n",
            here(&host)
        );
        stream.write_all(head.as_bytes()).unwrap();
        // Far shorter than the body wait, so an answer after reading the body would be late.
        stream
            .set_read_timeout(Some(Duration::from_millis(200)))
            .unwrap();
        let mut first = [0u8; 12];
        stream
            .read_exact(&mut first)
            .unwrap_or_else(|e| panic!("{path}: {e}"));
        let first = String::from_utf8_lossy(&first).into_owned();
        assert_eq!(first, format!("HTTP/1.1 {expected}"), "{path}");
    }
    assert_eq!(ran.load(Ordering::SeqCst), 0);
}

#[test]
fn a_request_past_the_header_cap_is_refused() {
    let (host, _) = host(fast());
    let long = format!("X-Pad: {}\r\n", "a".repeat(2000));
    assert_eq!(status(&get(&host, "/view", &long)), 431);
    let short = format!("X-Pad: {}\r\n", "a".repeat(500));
    assert_eq!(status(&get(&host, "/view", &short)), 200);
    // A header that never ends is refused once it passes the cap, not held to the deadline.
    let mut stream = connect(&host);
    stream
        .write_all(format!("GET /view HTTP/1.1\r\nX-Pad: {}", "a".repeat(2000)).as_bytes())
        .unwrap();
    stream
        .set_read_timeout(Some(Duration::from_millis(200)))
        .unwrap();
    let mut first = [0u8; 12];
    stream.read_exact(&mut first).unwrap();
    assert_eq!(&first, b"HTTP/1.1 431");
}

#[test]
fn a_slow_header_is_dropped() {
    let (host, _) = host(fast());
    let mut stream = connect(&host);
    let started = Instant::now();
    stream.write_all(b"GET /view HTTP/1.1\r\n").unwrap();
    // A header line every 100 ms: each comes soon, the whole never does within 400 ms.
    let mut sent_all = true;
    for _ in 0..15 {
        thread::sleep(Duration::from_millis(100));
        if stream.write_all(b"X-Drip: a\r\n").is_err() {
            sent_all = false;
            break;
        }
    }
    let _ = stream.write_all(here(&host).as_bytes());
    let _ = stream.write_all(b"\r\n");
    let answer = read_all(&mut stream);
    assert_eq!(answer, "", "a slow header was answered");
    assert!(!sent_all || started.elapsed() < Duration::from_secs(5));
}

#[test]
fn a_stalled_body_is_dropped() {
    let (host, ran) = host(fast());
    let mut stream = connect(&host);
    let head = format!(
        "POST /change HTTP/1.1\r\n{}{}Content-Length: 10\r\n\r\nhalf.",
        here(&host),
        bearer()
    );
    stream.write_all(head.as_bytes()).unwrap();
    let started = Instant::now();
    assert_eq!(read_all(&mut stream), "");
    assert!(started.elapsed() < Duration::from_secs(4));
    assert_eq!(ran.load(Ordering::SeqCst), 0);
}

/// Sends `path` a body of ten bytes, one every 80 ms, and gives the answer.
fn drip(host: &Host, path: &str, extra: &str) -> String {
    let mut stream = connect(host);
    let head = format!(
        "POST {path} HTTP/1.1\r\n{}{extra}Content-Length: 10\r\n\r\n",
        here(host)
    );
    stream.write_all(head.as_bytes()).unwrap();
    for _ in 0..10 {
        thread::sleep(Duration::from_millis(80));
        if stream.write_all(b"x").is_err() {
            break;
        }
    }
    read_all(&mut stream)
}

#[test]
fn a_dripped_session_body_is_dropped() {
    let (host, ran) = host(fast());
    // Each byte comes within the body wait, so a change takes the drip whole.
    assert_eq!(status(&drip(&host, "/change", &bearer())), 200);
    assert_eq!(ran.load(Ordering::SeqCst), 1);
    // The launch route's body must be whole within the header deadline, 400 ms.
    assert_eq!(drip(&host, "/session", ""), "");
    assert_eq!(ran.load(Ordering::SeqCst), 1);
    // Sent at once, it is taken.
    assert_eq!(status(&post(&host, "/session", "", "code")), 200);
}

#[test]
fn a_body_past_its_routes_cap_is_refused() {
    let small = Route::change("/small", |_| Response::ok("text/plain", Vec::new())).cap(10);
    let (host, _) = host_with(fast(), vec![small]);
    assert_eq!(
        status(&post(&host, "/small", &bearer(), &"a".repeat(10))),
        200
    );
    assert_eq!(
        status(&post(&host, "/small", &bearer(), &"a".repeat(11))),
        413
    );
    assert_eq!(status(&post(&host, "/session", "", &"a".repeat(65))), 413);
    let mut stream = connect(&host);
    let head = format!(
        "POST /change HTTP/1.1\r\n{}{}Content-Length: {}\r\n\r\n",
        here(&host),
        bearer(),
        BODY_CAP + 1
    );
    stream.write_all(head.as_bytes()).unwrap();
    assert_eq!(status(&read_all(&mut stream)), 413);
}

#[test]
fn a_slow_reader_is_dropped() {
    let big: &'static [u8] = Box::leak(vec![b'a'; 64 * 1024 * 1024].into_boxed_slice());
    let limits = Limits {
        connections: 1,
        ..fast()
    };
    let (host, _) = host_with(limits, vec![Route::file("/big", "text/plain", big)]);
    // Asks for far more than the buffers hold, and takes none of it.
    let mut stalled = connect(&host);
    stalled
        .write_all(format!("GET /big HTTP/1.1\r\n{}\r\n", here(&host)).as_bytes())
        .unwrap();
    thread::sleep(Duration::from_millis(1500));
    // Dropped after the write limit, the one connection is free again.
    assert_eq!(status(&get(&host, "/view", "")), 200);
    drop(stalled);
}

#[test]
fn connections_past_the_cap_are_refused() {
    let limits = Limits {
        connections: 2,
        header_time: Duration::from_millis(600),
        ..fast()
    };
    let (host, _) = host(limits);
    let mut held = Vec::new();
    for _ in 0..2 {
        let mut stream = connect(&host);
        stream.write_all(b"GET /view HTTP/1.1\r\n").unwrap();
        held.push(stream);
    }
    thread::sleep(Duration::from_millis(100));
    let answer = get(&host, "/view", "");
    assert_eq!(status(&answer), 503);
    assert!(answer.contains("Content-Security-Policy"));
    // Once the held ones are dropped at their header deadline, a new one is served.
    thread::sleep(Duration::from_millis(900));
    assert_eq!(status(&get(&host, "/view", "")), 200);
}

#[test]
fn every_answer_carries_the_security_headers() {
    let (host, _) = host(fast());
    let port = host.port();
    let answers = [
        get(&host, "/view", ""),
        get(&host, "/data", &bearer()),
        get(&host, "/view", "Content-Length: 1\r\n"),
        get(&host, "/data", ""),
        get(&host, "/view", "Origin: http://evil.example\r\n"),
        get(&host, "/missing", ""),
        get(&host, "/change", ""),
        ask(
            &host,
            &format!("POST /change HTTP/1.1\r\n{}\r\n", here(&host)),
        ),
        post(&host, "/session", "", &"a".repeat(65)),
        ask(
            &host,
            &format!("GET /view HTTP/1.1\r\nHost: localhost:{port}\r\n\r\n"),
        ),
        get(&host, "/view", &format!("X-Pad: {}\r\n", "a".repeat(2000))),
    ];
    let statuses: Vec<u16> = answers.iter().map(|a| status(a)).collect();
    assert_eq!(
        statuses,
        [200, 200, 400, 401, 403, 404, 405, 411, 413, 421, 431]
    );
    for answer in &answers {
        let head = format!("{}\r\n", answer.split("\r\n\r\n").next().unwrap());
        for line in [
            "Content-Security-Policy: default-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'",
            "X-Frame-Options: DENY",
            "X-Content-Type-Options: nosniff",
            "Referrer-Policy: no-referrer",
            "Cache-Control: no-store",
            "Connection: close",
        ] {
            assert!(
                head.contains(&format!("\r\n{line}\r\n")),
                "{line} missing from {head}"
            );
        }
        assert!(!head.to_ascii_lowercase().contains("access-control-allow"));
    }
}

#[test]
fn a_view_not_in_the_table_is_not_served() {
    let (host, _) = host(fast());
    let answer = get(&host, "/view", "");
    assert_eq!(body(&answer), String::from_utf8_lossy(VIEW));
    assert!(answer.contains("\r\nContent-Type: text/html\r\n"));
    assert_eq!(status(&get(&host, "/view?x=1", "")), 200);
    for path in [
        "/missing",
        "/VIEW",
        "/view/",
        "/view/../view",
        "//view",
        "/",
    ] {
        let answer = get(&host, path, "");
        assert_eq!(status(&answer), 404, "{path}");
        assert_eq!(body(&answer), "", "{path}");
    }
    let answer = ask(
        &host,
        &format!("GET http://127.0.0.1/view HTTP/1.1\r\n{}\r\n", here(&host)),
    );
    assert_eq!(status(&answer), 400);
}

#[test]
fn no_get_changes_anything() {
    let (host, ran) = host(fast());
    for method in ["GET", "HEAD", "PUT", "DELETE"] {
        for path in ["/change", "/session"] {
            let answer = ask(
                &host,
                &format!(
                    "{method} {path} HTTP/1.1\r\n{}{}\r\n",
                    here(&host),
                    bearer()
                ),
            );
            assert_eq!(status(&answer), 405, "{method} {path}");
        }
    }
    assert_eq!(ran.load(Ordering::SeqCst), 0);
    // A change is a POST, and with a session.
    assert_eq!(status(&post(&host, "/change", "", "x")), 401);
    assert_eq!(ran.load(Ordering::SeqCst), 0);
    assert_eq!(status(&post(&host, "/change", &bearer(), "x")), 200);
    assert_eq!(ran.load(Ordering::SeqCst), 1);
}
