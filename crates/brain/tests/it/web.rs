//! The web host over a raw `TcpStream`, with a test view table and limits in milliseconds.

use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use brain::web::{BODY_CAP, Host, Limits, Response, Route, serve};

const LIVE: &str = "live-token";
const VIEW: &[u8] = b"<!doctype html><title>view</title>";

fn fast() -> Limits {
    Limits {
        header_time: Duration::from_millis(400),
        header_bytes: 1024,
        cookie_bytes: 4096,
        body_idle: Duration::from_millis(300),
        write_idle: Duration::from_millis(300),
        connections: Limits::default().connections,
        launch_body: 64,
        drain: Duration::from_millis(300),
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
        Route::change("/change", BODY_CAP, move |body| {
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
    let sessions = Box::new(|t: &str| (t == LIVE).then(|| "proof".to_string()));
    let host = serve(listener, routes, sessions, limits).unwrap();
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

/// Whether a read error is the server closing the connection, as against the client giving up.
fn closed(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted | ErrorKind::BrokenPipe
    )
}

/// Everything the server sends until it closes. A reset is an end; the client's own read limit
/// running out fails the test, since the server neither answered nor closed.
fn read_all(stream: &mut TcpStream) -> String {
    let mut out = Vec::new();
    let mut chunk = [0u8; 64 * 1024];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => out.extend_from_slice(&chunk[..n]),
            Err(e) if closed(&e) => break,
            Err(e) => panic!("the server neither answered nor closed: {e}"),
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Sends `raw` whole and gives the answer.
fn ask(host: &Host, raw: &str) -> String {
    ask_bytes(host, raw.as_bytes())
}

fn ask_bytes(host: &Host, raw: &[u8]) -> String {
    let mut stream = connect(host);
    stream.write_all(raw).unwrap();
    read_all(&mut stream)
}

/// Asks for `path` until it is served, for up to 5 seconds, taking a 503 or a reset as not yet:
/// a slot may be held a moment after its client has its answer.
fn served(host: &Host, path: &str) -> String {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        let mut stream = connect(host);
        let sent =
            stream.write_all(format!("GET {path} HTTP/1.1\r\n{}\r\n", here(host)).as_bytes());
        let answer = if sent.is_ok() {
            read_all(&mut stream)
        } else {
            String::new()
        };
        if !answer.is_empty() && status(&answer) != 503 {
            return answer;
        }
        assert!(
            Instant::now() < until,
            "{path} was not served within 5 seconds"
        );
        thread::sleep(Duration::from_millis(50));
    }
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

/// Reads the first 12 bytes of the answer within 2 seconds, far less than any server limit the
/// caller sets, so an answer that waited for the body would be late.
fn first_line_soon(stream: &mut TcpStream) -> String {
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut first = [0u8; 12];
    stream.read_exact(&mut first).unwrap();
    String::from_utf8_lossy(&first).into_owned()
}

#[test]
fn the_default_limits_are_the_specs() {
    let limits = Limits::default();
    assert_eq!(limits.header_time, Duration::from_secs(10));
    assert_eq!(limits.header_bytes, 16 * 1024);
    assert_eq!(limits.cookie_bytes, 64 * 1024);
    assert_eq!(limits.body_idle, Duration::from_secs(10));
    assert_eq!(limits.write_idle, Duration::from_secs(10));
    assert_eq!(limits.connections, 16);
    assert_eq!(limits.launch_body, 1024);
    assert_eq!(limits.drain, Duration::from_secs(1));
    assert_eq!(BODY_CAP, 1024 * 1024);
}

#[test]
fn a_get_with_a_body_is_refused() {
    let (host, _) = host(fast());
    assert_eq!(status(&get(&host, "/view", "")), 200);
    assert_eq!(status(&get(&host, "/view", "Content-Length: 0\r\n")), 200);
    assert_eq!(status(&get(&host, "/view", "Content-Length: 5\r\n")), 400);
}

#[test]
fn a_length_that_is_not_a_number_is_refused() {
    let (host, ran) = host(fast());
    for length in ["+1", "x", "2, 2", "", "18446744073709551616"] {
        let line = format!("Content-Length: {length}\r\n");
        assert_eq!(status(&get(&host, "/view", &line)), 400, "GET {length:?}");
        let answer = ask(
            &host,
            &format!(
                "POST /change HTTP/1.1\r\n{}{}{line}\r\nhi",
                here(&host),
                bearer()
            ),
        );
        assert_eq!(status(&answer), 400, "POST {length:?}");
    }
    assert_eq!(ran.load(Ordering::SeqCst), 0);
}

#[test]
fn a_body_is_its_length_and_no_more() {
    let (host, _) = host(fast());
    let answer = ask(
        &host,
        &format!(
            "POST /change HTTP/1.1\r\n{}{}Content-Length: 2\r\n\r\nhiEXTRA",
            here(&host),
            bearer()
        ),
    );
    assert_eq!(status(&answer), 200);
    assert_eq!(body(&answer), "hi");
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
    let right = format!("Origin: http://127.0.0.1:{port}\r\n");
    for wrong in [
        "Origin: http://evil.example\r\n".to_string(),
        format!("Origin: http://localhost:{port}\r\n"),
        format!("Origin: https://127.0.0.1:{port}\r\n"),
        "Origin: null\r\n".to_string(),
    ] {
        assert_eq!(status(&get(&host, "/view", &wrong)), 403, "{wrong}");
    }
    // A right Origin does not cover a wrong one after it: two are refused from the form.
    let both = format!("{right}Origin: http://evil.example\r\n");
    assert_eq!(status(&get(&host, "/view", &both)), 400, "{both}");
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
fn a_repeated_host_origin_or_length_is_refused() {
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
    // A second Origin is refused as a second Host is, even one equal to the first.
    let origin = format!("Origin: http://127.0.0.1:{}\r\n", host.port());
    let answer = post(
        &host,
        "/change",
        &format!("{}{origin}{origin}", bearer()),
        "hi",
    );
    assert_eq!(status(&answer), 400, "{answer}");
    // A second Authorization, live first or last, is refused, not read either way.
    let wrong = "Authorization: Bearer wrong\r\n";
    for twice in [
        format!("{wrong}{}", bearer()),
        format!("{}{wrong}", bearer()),
    ] {
        assert_eq!(
            status(&post(&host, "/change", &twice, "hi")),
            400,
            "{twice}"
        );
    }
    assert_eq!(ran.load(Ordering::SeqCst), 0);
}

#[test]
fn a_refused_request_is_answered_before_its_body() {
    let limits = Limits {
        body_idle: Duration::from_secs(10),
        header_time: Duration::from_secs(10),
        ..fast()
    };
    let (host, ran) = host(limits);
    // Headers alone, with a body promised that never comes: each is answered from the headers.
    for (path, extra, length, expected) in [
        ("/change", String::new(), 100, 401),
        ("/change", bearer(), BODY_CAP + 1, 413),
        ("/view", String::new(), 100, 405),
        ("/session", String::new(), 65, 413),
    ] {
        let mut stream = connect(&host);
        let head = format!(
            "POST {path} HTTP/1.1\r\n{}Content-Length: {length}\r\n{extra}\r\n",
            here(&host)
        );
        stream.write_all(head.as_bytes()).unwrap();
        assert_eq!(
            first_line_soon(&mut stream),
            format!("HTTP/1.1 {expected}"),
            "{path}"
        );
    }
    assert_eq!(ran.load(Ordering::SeqCst), 0);
}

#[test]
fn a_change_without_a_session_is_refused_before_its_length() {
    let (host, ran) = host(fast());
    let no_length = ask(
        &host,
        &format!("POST /change HTTP/1.1\r\n{}\r\n", here(&host)),
    );
    assert_eq!(status(&no_length), 401);
    let past_cap = format!("Content-Length: {}\r\n", BODY_CAP + 1);
    let past_cap = ask(
        &host,
        &format!("POST /change HTTP/1.1\r\n{}{past_cap}\r\n", here(&host)),
    );
    assert_eq!(status(&past_cap), 401);
    assert_eq!(body(&past_cap), "");
    assert_eq!(ran.load(Ordering::SeqCst), 0);
}

#[test]
fn a_refused_upload_still_reads_its_answer() {
    let small = Route::change("/small", 10, |_| Response::ok("text/plain", Vec::new()));
    let (host, ran) = host_with(
        Limits {
            drain: Duration::from_secs(1),
            ..fast()
        },
        vec![small],
    );
    let mut stream = connect(&host);
    let upload = vec![b'a'; 1024 * 1024];
    let head = format!(
        "POST /small HTTP/1.1\r\n{}{}Content-Length: {}\r\n\r\n",
        here(&host),
        bearer(),
        upload.len()
    );
    stream.write_all(head.as_bytes()).unwrap();
    // Written whole, as a browser sends a file, whatever the server answered meanwhile.
    let _ = stream.write_all(&upload);
    assert_eq!(status(&read_all(&mut stream)), 413);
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
    assert_eq!(first_line_soon(&mut stream), "HTTP/1.1 431");
}

/// Cookies have a cap of their own: what does not fit the header cap beside them is still refused.
#[test]
fn cookies_are_held_to_their_own_cap() {
    let (host, _) = host(fast());
    let jar = |n: usize| format!("Cookie: a={}\r\n", "c".repeat(n));
    assert_eq!(status(&get(&host, "/view", &jar(3000))), 200);
    let lower = format!("cookie: a=1\r\nCOOKIE: {}\r\n", "c".repeat(2000));
    assert_eq!(status(&get(&host, "/view", &lower)), 200);
    assert_eq!(status(&get(&host, "/view", &jar(5000))), 431);
    let both = format!("{}X-Pad: {}\r\n", jar(3000), "a".repeat(2000));
    assert_eq!(status(&get(&host, "/view", &both)), 431);
    // A cookie line that never ends is refused once it passes its cap.
    let mut stream = connect(&host);
    let start = format!("GET /view HTTP/1.1\r\nCookie: {}", "c".repeat(5000));
    stream.write_all(start.as_bytes()).unwrap();
    assert_eq!(first_line_soon(&mut stream), "HTTP/1.1 431");
}

/// A cookie line at its cap counts the same whether the blank line comes with it or after it.
#[test]
fn a_cookie_line_at_its_cap_is_taken_however_it_is_split() {
    let limits = Limits {
        header_time: Duration::from_secs(10),
        ..fast()
    };
    let (host, _) = host(limits);
    // `Cookie: a=` and the value, without the line break: 4096 is the cap of `fast()`.
    let line = |n: usize| format!("Cookie: a={}", "c".repeat(n - "Cookie: a=".len()));
    for (n, want) in [(4096, 200), (4097, 431)] {
        let whole = get(&host, "/view", &format!("{}\r\n", line(n)));
        assert_eq!(status(&whole), want, "{n} whole");
        let mut stream = connect(&host);
        let head = format!("GET /view HTTP/1.1\r\n{}{}\r\n", here(&host), line(n));
        stream.write_all(head.as_bytes()).unwrap();
        thread::sleep(Duration::from_millis(50));
        // Refused already where the line is past its cap.
        let _ = stream.write_all(b"\r\n");
        assert_eq!(status(&read_all(&mut stream)), want, "{n} split");
    }
}

/// A name that could still be `Cookie` is not held against the header cap while it arrives.
#[test]
fn a_head_at_the_cap_is_taken_when_a_cookie_name_is_split() {
    let limits = Limits {
        header_time: Duration::from_secs(10),
        ..fast()
    };
    let (host, _) = host(limits);
    let start = format!("GET /view HTTP/1.1\r\n{}X-Pad: ", here(&host));
    // With the line break before the cookie, exactly the cap of 1024 bytes besides cookies.
    let head = format!("{start}{}", "a".repeat(1022 - start.len()));
    let mut stream = connect(&host);
    stream
        .write_all(format!("{head}\r\nCook").as_bytes())
        .unwrap();
    thread::sleep(Duration::from_millis(50));
    stream.write_all(b"ie: a=1\r\n\r\n").unwrap();
    assert_eq!(status(&read_all(&mut stream)), 200);
}

#[test]
fn a_head_just_inside_the_cap_is_taken_however_it_is_split() {
    let limits = Limits {
        header_time: Duration::from_secs(10),
        ..fast()
    };
    let (host, _) = host(limits);
    let start = format!("GET /view HTTP/1.1\r\n{}X-Pad: ", here(&host));
    // The head, without its blank line, is exactly the cap of 1024 bytes.
    let head = format!("{start}{}", "a".repeat(1024 - start.len()));
    assert_eq!(head.len(), 1024);
    let mut stream = connect(&host);
    stream.write_all(format!("{head}\r\n").as_bytes()).unwrap();
    thread::sleep(Duration::from_millis(50));
    stream.write_all(b"\r\n").unwrap();
    assert_eq!(status(&read_all(&mut stream)), 200);
}

/// The blank line cut at each of its four bytes, for a head and for a cookie line at the cap and
/// one byte past it.
#[test]
fn a_blank_line_is_found_however_it_is_split() {
    let limits = Limits {
        header_time: Duration::from_secs(10),
        ..fast()
    };
    let (host, _) = host(limits);
    let start = format!("GET /view HTTP/1.1\r\n{}", here(&host));
    let head = |n: usize| format!("{start}X-Pad: {}", "a".repeat(n - start.len() - 7));
    let jar = |n: usize| format!("{start}Cookie: a={}", "c".repeat(n - "Cookie: a=".len()));
    for (raw, want) in [
        (head(1024), 200),
        (head(1025), 431),
        (jar(4096), 200),
        (jar(4097), 431),
    ] {
        for cut in 0..=4 {
            let mut stream = connect(&host);
            let (before, after) = b"\r\n\r\n".split_at(cut);
            stream
                .write_all(&[raw.as_bytes(), before].concat())
                .unwrap();
            thread::sleep(Duration::from_millis(50));
            // Refused already where the head could no longer end within its cap.
            let _ = stream.write_all(after);
            assert_eq!(status(&read_all(&mut stream)), want, "cut at {cut}");
        }
    }
}

#[test]
fn a_cookie_that_is_not_utf8_is_ignored() {
    let (host, _) = host(fast());
    // A byte that is no UTF-8, and U+0085, a control character that is not ASCII.
    for value in [&b"\xe9"[..], &b"\xc2\x85"[..]] {
        let mut raw = format!("GET /view HTTP/1.1\r\n{}Cookie: a=", here(&host)).into_bytes();
        raw.extend_from_slice(value);
        raw.extend_from_slice(b"\r\n\r\n");
        assert_eq!(status(&ask_bytes(&host, &raw)), 200, "{value:?}");
    }
}

#[test]
fn a_slow_header_is_dropped() {
    let (host, _) = host(fast());
    let mut stream = connect(&host);
    let started = Instant::now();
    stream.write_all(b"GET /view HTTP/1.1\r\n").unwrap();
    // A header line every 100 ms: each comes soon, the whole never does within 400 ms.
    for _ in 0..15 {
        thread::sleep(Duration::from_millis(100));
        if stream.write_all(b"X-Drip: a\r\n").is_err() {
            break;
        }
    }
    let _ = stream.write_all(here(&host).as_bytes());
    let _ = stream.write_all(b"\r\n");
    assert_eq!(read_all(&mut stream), "", "a slow header was answered");
    assert!(started.elapsed() < Duration::from_secs(4));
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

#[test]
fn a_body_is_held_to_the_idle_limit_not_the_header_one() {
    let limits = Limits {
        header_time: Duration::from_secs(3),
        body_idle: Duration::from_millis(300),
        ..fast()
    };
    let (host, ran) = host(limits);
    let mut stream = connect(&host);
    let head = format!(
        "POST /change HTTP/1.1\r\n{}{}Content-Length: 10\r\n\r\nhalf.",
        here(&host),
        bearer()
    );
    stream.write_all(head.as_bytes()).unwrap();
    let started = Instant::now();
    assert_eq!(read_all(&mut stream), "");
    assert!(
        started.elapsed() < Duration::from_millis(1500),
        "{:?}",
        started.elapsed()
    );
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
    let limits = Limits {
        body_idle: Duration::from_secs(10),
        ..fast()
    };
    let (host, ran) = host(limits);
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
    let small = Route::change("/small", 10, |_| Response::ok("text/plain", Vec::new()));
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
    // Dropped after the write limit, the one connection is free again.
    assert_eq!(status(&served(&host, "/view")), 200);
    drop(stalled);
}

#[test]
fn a_slow_but_steady_reader_gets_it_all() {
    let big: &'static [u8] = Box::leak(vec![b'a'; 8 * 1024 * 1024].into_boxed_slice());
    let (host, _) = host_with(fast(), vec![Route::file("/big", "text/plain", big)]);
    let mut stream = connect(&host);
    stream
        .write_all(format!("GET /big HTTP/1.1\r\n{}\r\n", here(&host)).as_bytes())
        .unwrap();
    let mut got = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        thread::sleep(Duration::from_millis(10));
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => got.extend_from_slice(&chunk[..n]),
            Err(e) => panic!("cut off after {} bytes: {e}", got.len()),
        }
    }
    let answer = String::from_utf8(got).unwrap();
    assert_eq!(status(&answer), 200);
    assert_eq!(body(&answer).len(), big.len());
}

#[test]
fn a_handler_that_panics_gives_its_connection_back() {
    let boom = Route::read("/boom", || panic!("a handler that fails"));
    let limits = Limits {
        connections: 1,
        ..fast()
    };
    let (host, _) = host_with(limits, vec![boom]);
    let answer = get(&host, "/boom", &bearer());
    assert_eq!(answer, "");
    assert_eq!(status(&served(&host, "/view")), 200);
}

#[test]
fn a_change_does_not_run_once_the_host_is_dropped() {
    let limits = Limits {
        body_idle: Duration::from_secs(5),
        ..fast()
    };
    let (host, ran) = host(limits);
    let mut stream = connect(&host);
    let head = format!(
        "POST /change HTTP/1.1\r\n{}{}Content-Length: 10\r\n\r\nhalf.",
        here(&host),
        bearer()
    );
    stream.write_all(head.as_bytes()).unwrap();
    thread::sleep(Duration::from_millis(200));
    drop(host);
    let _ = stream.write_all(b"rest.");
    assert_eq!(read_all(&mut stream), "");
    assert_eq!(ran.load(Ordering::SeqCst), 0);
}

/// A head that comes whole only after the drop is asked nothing of: not even its session.
#[test]
fn a_head_that_ends_after_the_drop_asks_for_no_session() {
    let asked = Arc::new(AtomicUsize::new(0));
    let counting = Arc::clone(&asked);
    let sessions = Box::new(move |_: &str| {
        counting.fetch_add(1, Ordering::SeqCst);
        Some("proof".to_string())
    });
    let limits = Limits {
        header_time: Duration::from_secs(5),
        ..fast()
    };
    let routes = vec![Route::alive("/alive")];
    let listener = brain_platform::web::listen().unwrap();
    let host = serve(listener, routes, sessions, limits).unwrap();
    assert_eq!(status(&post(&host, "/alive", &bearer(), "")), 200);
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    let mut stream = connect(&host);
    let head = format!("POST /alive HTTP/1.1\r\n{}", here(&host));
    stream.write_all(head.as_bytes()).unwrap();
    thread::sleep(Duration::from_millis(200));
    drop(host);
    let _ = stream.write_all(format!("{}\r\n", bearer()).as_bytes());
    assert_eq!(read_all(&mut stream), "");
    assert_eq!(asked.load(Ordering::SeqCst), 1);
}

#[test]
fn a_running_change_has_finished_when_the_host_is_dropped() {
    let (started, done) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let (s, d) = (Arc::clone(&started), Arc::clone(&done));
    let slow = Route::change("/slow", 10, move |_| {
        s.store(true, Ordering::SeqCst);
        thread::sleep(Duration::from_millis(300));
        d.store(true, Ordering::SeqCst);
        Response::ok("text/plain", Vec::new())
    });
    let (host, _) = host_with(fast(), vec![slow]);
    let mut stream = connect(&host);
    let head = format!(
        "POST /slow HTTP/1.1\r\n{}{}Content-Length: 1\r\n\r\nx",
        here(&host),
        bearer()
    );
    stream.write_all(head.as_bytes()).unwrap();
    while !started.load(Ordering::SeqCst) {
        thread::sleep(Duration::from_millis(5));
    }
    drop(host);
    assert!(
        done.load(Ordering::SeqCst),
        "the host was dropped with a change still running"
    );
}

#[test]
fn connections_past_the_cap_are_refused() {
    let limits = Limits {
        connections: 2,
        header_time: Duration::from_secs(2),
        ..fast()
    };
    let (host, _) = host(limits);
    let mut held = Vec::new();
    for _ in 0..2 {
        let mut stream = connect(&host);
        stream.write_all(b"GET /view HTTP/1.1\r\n").unwrap();
        held.push(stream);
    }
    // The third sends nothing and only reads: the 503 is sent without reading the request.
    let until = Instant::now() + Duration::from_secs(5);
    let answer = loop {
        let answer = read_all(&mut connect(&host));
        if !answer.is_empty() {
            break answer;
        }
        assert!(Instant::now() < until, "no 503 within 5 seconds");
    };
    assert_eq!(status(&answer), 503);
    assert!(answer.contains("Content-Security-Policy"));
    // Once the held ones are dropped at their header deadline, a new one is served.
    assert_eq!(status(&served(&host, "/view")), 200);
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
            &format!("POST /change HTTP/1.1\r\n{}{}\r\n", here(&host), bearer()),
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
            "Cross-Origin-Resource-Policy: same-origin",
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

// Sessions, over the real view table, with a store on a clock the test moves and launch files in
// a folder of the test's own.

/// A clock that stands still until a test moves it.
struct Moved(std::sync::Mutex<jiff::Timestamp>);

impl brain_platform::clock::Clock for Moved {
    fn now(&self) -> jiff::Timestamp {
        *self.0.lock().unwrap()
    }

    fn today(&self) -> jiff::civil::Date {
        self.now().to_zoned(jiff::tz::TimeZone::UTC).date()
    }
}

impl Moved {
    fn pass(&self, by: jiff::SignedDuration) {
        let mut now = self.0.lock().unwrap();
        *now = now.checked_add(by).unwrap();
    }
}

struct Viewed {
    host: Host,
    launcher: brain::web::Launcher,
    clock: Arc<Moved>,
    data: tempfile::TempDir,
}

fn viewed() -> Viewed {
    viewed_with(brain::web::Store::new)
}

/// A host over the view table whose codes are ended after `wait` of real time.
fn viewed_waiting(wait: Duration) -> Viewed {
    viewed_with(|clock| brain::web::Store::with_wait(clock, wait))
}

fn viewed_with(
    store: impl Fn(Arc<dyn brain_platform::clock::Clock>) -> brain::web::Store,
) -> Viewed {
    let clock = Arc::new(Moved(std::sync::Mutex::new(
        "2026-12-22T09:00:00Z".parse().unwrap(),
    )));
    let store = Arc::new(store(clock.clone()));
    let listener = brain_platform::web::listen().unwrap();
    let host = serve(
        listener,
        brain::web::table(&store),
        brain::web::sessions(&store),
        Limits::default(),
    )
    .unwrap();
    let data = tempfile::tempdir().unwrap();
    let launcher = brain::web::Launcher {
        views: brain::web::Views::On(host.port()),
        store,
        data: data.path().to_path_buf(),
    };
    Viewed {
        host,
        launcher,
        clock,
        data,
    }
}

/// What the control endpoint answers `message`, as the daemon's would.
fn control(v: &Viewed, message: &str) -> serde_json::Value {
    serde_json::from_slice(&brain::web::answer_control(message.as_bytes(), &v.launcher)).unwrap()
}

/// A launch file for the status view: its code and its path.
fn opened(v: &Viewed) -> (String, std::path::PathBuf) {
    let answer = control(v, r#"{"open":"status"}"#);
    let file = std::path::PathBuf::from(answer["file"].as_str().unwrap());
    let page = std::fs::read_to_string(&file).unwrap();
    let code = page.split("#c=").nth(1).unwrap().split('"').next().unwrap();
    (code.to_string(), file)
}

/// Spends `code`: the session's token and proof, or the status that refused it.
fn spend(v: &Viewed, code: &str) -> Result<(String, String), u16> {
    let answer = post(&v.host, "/session", "", code);
    if status(&answer) != 200 {
        return Err(status(&answer));
    }
    let session: serde_json::Value = serde_json::from_str(body(&answer)).unwrap();
    let field = |name: &str| session[name].as_str().unwrap().to_string();
    Ok((field("token"), field("proof")))
}

fn as_session(token: &str) -> String {
    format!("Authorization: Bearer {token}\r\n")
}

/// What `/alive` answers `token`: its status and body.
fn alive(v: &Viewed, token: &str) -> (u16, String) {
    let answer = post(&v.host, "/alive", &as_session(token), "");
    (status(&answer), body(&answer).to_string())
}

fn session(v: &Viewed) -> (String, String) {
    spend(v, &opened(v).0).unwrap()
}

#[test]
fn an_api_request_without_a_session_gets_nothing() {
    let v = viewed();
    let (token, _) = session(&v);
    for extra in [
        String::new(),
        as_session(""),
        as_session(&"0".repeat(64)),
        as_session(&token[..63]),
        format!("Authorization: Basic {token}\r\n"),
    ] {
        let answer = post(&v.host, "/alive", &extra, "");
        assert_eq!((status(&answer), body(&answer)), (401, ""), "{extra}");
    }
    assert_eq!(alive(&v, &token).0, 200);
}

#[test]
fn the_view_files_are_the_same_with_and_without_a_session() {
    let v = viewed();
    let (token, _) = session(&v);
    for path in ["/status", "/session.js"] {
        let without = get(&v.host, path, "");
        assert_eq!(status(&without), 200, "{path}");
        assert_eq!(without, get(&v.host, path, &as_session(&token)), "{path}");
        assert!(!without.contains(&token));
    }
}

/// Another local server's cookies, sent with the page and its script, do not keep them from loading
/// or the code from being spent.
#[test]
fn the_page_and_its_script_load_with_20_kib_of_cookies() {
    let v = viewed();
    let jar: String = (0..5)
        .map(|i| format!("Cookie: other{i}={}\r\n", "c".repeat(4096)))
        .collect();
    assert!(jar.len() > 20 * 1024);
    for path in ["/status", "/session.js"] {
        assert_eq!(status(&get(&v.host, path, &jar)), 200, "{path}");
    }
    let (code, _) = opened(&v);
    assert!(spend(&v, &code).is_ok());
}

#[test]
fn a_launch_code_works_once() {
    let v = viewed();
    let (code, _) = opened(&v);
    assert!(spend(&v, &code).is_ok());
    assert_eq!(spend(&v, &code), Err(401));
    assert_eq!(spend(&v, ""), Err(401), "a spent code is no empty one");
    assert_eq!(spend(&v, &"0".repeat(64)), Err(401));
    // Eight spends at once with one code: one session.
    let (code, _) = opened(&v);
    let start = std::sync::Barrier::new(8);
    let won = thread::scope(|scope| {
        let tries: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    start.wait();
                    v.launcher.store.session(&code).is_some()
                })
            })
            .collect();
        tries
            .into_iter()
            .map(|t| t.join().unwrap())
            .filter(|won| *won)
            .count()
    });
    assert_eq!(won, 1);
}

#[test]
fn a_launch_code_expires_after_a_minute() {
    let v = viewed();
    let (code, _) = opened(&v);
    v.clock.pass(jiff::SignedDuration::from_secs(59));
    assert!(spend(&v, &code).is_ok());
    let (code, file) = opened(&v);
    v.clock.pass(jiff::SignedDuration::from_secs(60));
    assert_eq!(spend(&v, &code), Err(401));
    assert!(!file.exists(), "a launch file outlived its code");
}

#[test]
fn a_launch_code_is_given_only_over_the_private_channel() {
    let v = viewed();
    let store = &v.launcher.store;
    let (token, _) = session(&v);
    assert_eq!(store.codes_made(), 1);
    for path in ["/status", "/session.js", "/session", "/alive"] {
        for extra in [String::new(), as_session(&token)] {
            get(&v.host, path, &extra);
            post(&v.host, path, &extra, "");
            post(&v.host, path, &extra, &"0".repeat(64));
        }
    }
    assert_eq!(store.codes_made(), 1);
    control(&v, r#"{"open":"status"}"#);
    assert_eq!(store.codes_made(), 2);
}

#[test]
fn the_launch_file_is_this_users_alone_and_goes_once_used() {
    let v = viewed();
    let (code, file) = opened(&v);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&file), 0o600);
        assert_eq!(mode(file.parent().unwrap()), 0o700);
    }
    assert!(spend(&v, &code).is_ok());
    assert!(!file.exists(), "the launch file outlived its use");
}

#[test]
fn an_unused_session_ends() {
    let v = viewed();
    let (token, _) = session(&v);
    let almost = jiff::SignedDuration::from_secs(8 * 3600 - 60);
    v.clock.pass(almost);
    assert_eq!(alive(&v, &token).0, 200);
    // Used a moment ago, so it lives on past 8 hours from its start.
    v.clock.pass(almost);
    assert_eq!(alive(&v, &token).0, 200);
    v.clock.pass(jiff::SignedDuration::from_secs(8 * 3600));
    assert_eq!(alive(&v, &token), (401, String::new()));
}

#[test]
fn a_ninth_session_ends_the_oldest() {
    let v = viewed();
    let tokens: Vec<String> = (0..9).map(|_| session(&v).0).collect();
    assert_eq!(alive(&v, &tokens[0]).0, 401);
    for token in &tokens[1..] {
        assert_eq!(alive(&v, token).0, 200);
    }
}

/// Past 16 codes held, spent ones counted, the oldest goes with its launch file.
#[test]
fn a_seventeenth_code_ends_the_oldest() {
    let v = viewed();
    let codes: Vec<(String, std::path::PathBuf)> = (0..17).map(|_| opened(&v)).collect();
    let (first, first_file) = &codes[0];
    assert!(
        !first_file.exists(),
        "the oldest code's launch file is still there"
    );
    assert_eq!(spend(&v, first), Err(401));
    assert!(codes[16].1.exists());
    assert!(spend(&v, &codes[16].0).is_ok());
    // A spent code counts: one more drops the second, and the last still works.
    let (_, file) = opened(&v);
    assert!(!codes[1].1.exists());
    assert_eq!(spend(&v, &codes[1].0), Err(401));
    assert!(file.exists());
}

#[test]
fn alive_answers_the_proof_only_to_a_live_session() {
    let v = viewed();
    let (first, first_proof) = session(&v);
    let (second, second_proof) = session(&v);
    assert_ne!(first_proof, second_proof);
    for (token, proof) in [(&first, &first_proof), (&second, &second_proof)] {
        let (said, answer) = alive(&v, token);
        assert_eq!(said, 200);
        let answer: serde_json::Value = serde_json::from_str(&answer).unwrap();
        assert_eq!(answer["proof"].as_str(), Some(proof.as_str()));
        assert_ne!(token, proof);
    }
    let without = post(&v.host, "/alive", "", "");
    assert_eq!((status(&without), body(&without)), (401, ""));
    assert!(!without.contains(&first_proof));
    // A GET changes nothing and proves nothing, and the proof is asked for with no body.
    assert_eq!(status(&get(&v.host, "/alive", &as_session(&first))), 405);
    let with_body = post(&v.host, "/alive", &as_session(&first), "x");
    assert_eq!((status(&with_body), body(&with_body)), (400, ""));
}

#[test]
fn a_spent_code_is_still_said_to_be_spent_after_its_minute() {
    let v = viewed();
    let answer = control(&v, r#"{"open":"status"}"#);
    let id = answer["id"].as_str().unwrap().to_string();
    let file = std::path::PathBuf::from(answer["file"].as_str().unwrap());
    let page = std::fs::read_to_string(&file).unwrap();
    let code = page.split("#c=").nth(1).unwrap().split('"').next().unwrap();
    let spent = |v: &Viewed| control(v, &format!(r#"{{"spent":"{id}"}}"#))["spent"].clone();
    v.clock.pass(jiff::SignedDuration::from_secs(59));
    assert!(spend(&v, code).is_ok());
    v.clock.pass(jiff::SignedDuration::from_secs(2));
    assert_eq!(spent(&v), true);
    v.clock.pass(jiff::SignedDuration::from_secs(3 * 60));
    assert_eq!(spent(&v), true);
    // One that ran out unspent is not.
    let unspent = control(&v, r#"{"open":"status"}"#)["id"]
        .as_str()
        .unwrap()
        .to_string();
    v.clock.pass(jiff::SignedDuration::from_secs(61));
    assert_eq!(
        control(&v, &format!(r#"{{"spent":"{unspent}"}}"#))["spent"],
        false
    );
}

/// The real time a test store waits before it ends a code: long enough that a busy runner reads
/// a launch file before its timer takes it.
const CODE_WAIT: Duration = Duration::from_secs(2);

/// Polls `done` for up to 5 seconds.
fn soon(what: &str, done: impl Fn() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < Duration::from_secs(5), "{what}");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn an_unspent_launch_file_goes_with_no_other_request() {
    let v = viewed_waiting(CODE_WAIT);
    let (_, file) = opened(&v);
    v.clock.pass(jiff::SignedDuration::from_secs(60));
    soon("the unspent launch file stayed", || !file.exists());
}

#[test]
fn a_code_ends_when_the_clock_goes_back() {
    let v = viewed_waiting(CODE_WAIT);
    // The plain code first: its timer has started once its answer is here.
    let given = control(&v, r#"{"code":"status"}"#)["code"]
        .as_str()
        .unwrap()
        .to_string();
    let given_at = Instant::now();
    let (opened_code, file) = opened(&v);
    v.clock.pass(jiff::SignedDuration::from_hours(-1));
    soon("the launch file outlived its wait", || !file.exists());
    assert_eq!(spend(&v, &opened_code), Err(401));
    // The plain code has no file to show its end: it is ended once its own wait, and a margin
    // for its timer's thread, have passed since it was given.
    thread::sleep(
        (given_at + CODE_WAIT + Duration::from_secs(1)).saturating_duration_since(Instant::now()),
    );
    assert_eq!(spend(&v, &given), Err(401));
}

#[test]
fn an_unused_session_ends_when_the_clock_goes_back() {
    let v = viewed();
    let (token, _) = session(&v);
    v.clock.pass(jiff::SignedDuration::from_hours(-1));
    // Any use of the store looks at what it holds.
    v.launcher.store.spent("any id");
    // Eight hours of real time later, though the clock reads only seven past the last use.
    v.clock.pass(jiff::SignedDuration::from_hours(8));
    assert_eq!(alive(&v, &token), (401, String::new()));
}

#[test]
fn a_launch_file_that_could_not_be_removed_is_tried_again() {
    let v = viewed();
    let (code, file) = opened(&v);
    // A folder where the file was cannot be removed as a file.
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    std::fs::write(file.join("held"), "").unwrap();
    assert!(spend(&v, &code).is_ok());
    std::fs::remove_dir_all(&file).unwrap();
    std::fs::write(&file, "a launch file again").unwrap();
    // Any use of the store looks at what it holds.
    v.launcher.store.spent("any id");
    assert!(
        !file.exists(),
        "a launch file that could not be removed was forgotten"
    );
}

#[test]
fn alive_answers_nothing_once_the_host_is_dropped() {
    let (asked, release) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let (a, r) = (Arc::clone(&asked), Arc::clone(&release));
    let sessions = Box::new(move |t: &str| {
        a.store(true, Ordering::SeqCst);
        while !r.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(5));
        }
        (t == LIVE).then(|| "the-proof".to_string())
    });
    let routes = vec![Route::alive("/alive")];
    let host = serve(
        brain_platform::web::listen().unwrap(),
        routes,
        sessions,
        fast(),
    )
    .unwrap();
    let port = host.port();
    let mut stream = connect(&host);
    let head = format!(
        "POST /alive HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{}\r\n",
        bearer()
    );
    stream.write_all(head.as_bytes()).unwrap();
    soon("the session was never asked", || {
        asked.load(Ordering::SeqCst)
    });
    let dropping = thread::spawn(move || drop(host));
    soon("the port still answers", || {
        TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err()
    });
    release.store(true, Ordering::SeqCst);
    let answer = read_all(&mut stream);
    dropping.join().unwrap();
    assert!(!answer.contains("the-proof"), "{answer}");
}

#[test]
fn a_launch_file_that_cannot_be_written_says_why_and_no_code() {
    let v = viewed();
    std::fs::write(v.data.path().join("web"), "a file where the folder goes").unwrap();
    let answer = control(&v, r#"{"open":"status"}"#);
    assert!(answer["failed"].is_string(), "{answer}");
    assert!(answer.get("off").is_none(), "the views are on: {answer}");
    let said = answer.to_string();
    assert!(!said.contains("#c="), "{said}");
    let hex_run = said
        .split(|c: char| !c.is_ascii_hexdigit())
        .any(|run| run.len() >= 64);
    assert!(!hex_run, "{said}");
}

/// An open whose launch file could not be written changes nothing: with 16 codes held, the most
/// there can be, the oldest still gives a session.
#[test]
fn a_launch_file_that_cannot_be_written_changes_no_code() {
    let v = viewed();
    let good: Vec<String> = (0..16)
        .map(|_| {
            let answer = control(&v, r#"{"code":"status"}"#);
            answer["code"].as_str().unwrap().to_string()
        })
        .collect();
    std::fs::write(v.data.path().join("web"), "a file where the folder goes").unwrap();
    for _ in 0..16 {
        assert!(control(&v, r#"{"open":"status"}"#)["failed"].is_string());
    }
    for code in &good {
        assert!(spend(&v, code).is_ok(), "a failed open ended a code");
    }
}

/// A data folder whose path is not UTF-8 cannot be named in an answer: `open` says why, makes no
/// code, and the endpoint answers on.
#[cfg(unix)]
#[test]
fn open_in_a_folder_that_is_not_utf8_says_why() {
    use std::os::unix::ffi::OsStrExt;
    let v = viewed();
    let launcher = brain::web::Launcher {
        views: v.launcher.views.clone(),
        store: Arc::clone(&v.launcher.store),
        data: v.data.path().join(std::ffi::OsStr::from_bytes(b"not-\xff")),
    };
    let ask = |message: &str| -> serde_json::Value {
        serde_json::from_slice(&brain::web::answer_control(message.as_bytes(), &launcher)).unwrap()
    };
    assert!(ask(r#"{"open":"status"}"#)["failed"].is_string());
    assert_eq!(v.launcher.store.codes_made(), 0);
    assert!(ask(r#"{"views":null}"#)["port"].is_u64());
}

#[cfg(unix)]
#[test]
fn a_linked_launch_folder_is_not_cleared() {
    let data = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let file = elsewhere
        .path()
        .join(format!("open-{}.html", "0".repeat(32)));
    std::fs::write(&file, "not brain's").unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), data.path().join("web")).unwrap();
    brain::web::clear_launch_files(data.path());
    assert!(file.exists());
}

/// A drop that cannot wake its thread, as when the process is out of file descriptors, lets the
/// thread go after its bound and goes on, so a hand over to the next release is never held up.
/// `Host::drop` and the daemon's control endpoint end their threads through this.
#[test]
fn a_thread_that_does_not_end_is_let_go() {
    let (keep, held) = std::sync::mpsc::channel::<()>();
    let stuck = std::thread::spawn(move || {
        let _ = held.recv();
    });
    let tried = Instant::now();
    let ended = brain::web::end_thread(stuck, "a test loop", Duration::from_millis(200), || {});
    assert!(!ended);
    assert!(tried.elapsed() < Duration::from_secs(5));
    drop(keep);

    // One that a wake reaches is ended and joined.
    let (wake, waiting) = std::sync::mpsc::channel::<()>();
    let woken = std::thread::spawn(move || {
        let _ = waiting.recv();
    });
    let ended = brain::web::end_thread(woken, "a test loop", Duration::from_secs(10), || {
        let _ = wake.send(());
    });
    assert!(ended);
}
