//! What the host makes of a slow client, a split request and a stop in the middle of one, with a
//! client that keeps its own time. The host over real sockets is tested in `tests/it/web.rs`.

use std::cell::Cell;
use std::collections::VecDeque;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Mutex;
use std::sync::mpsc::channel;

use super::*;

const LIVE: &str = "live-token";
const VIEW: &[u8] = b"<!doctype html><title>view</title>";
/// The Host line of `shared`'s port.
const HERE: &str = "Host: 127.0.0.1:9\r\n";

fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

fn limits() -> Limits {
    Limits {
        header_time: ms(400),
        header_bytes: 1024,
        cookie_bytes: 4096,
        body_idle: ms(300),
        write_idle: ms(300),
        launch_body: 64,
        drain: ms(300),
        ..Limits::default()
    }
}

fn shared(routes: Vec<Route>) -> Shared {
    Shared {
        routes,
        sessions: Box::new(|t| (t == LIVE).then(|| "proof".to_string())),
        limits: limits(),
        port: 9,
        open: RwLock::new(true),
    }
}

/// A route that gives back the body it was sent.
fn echoed(body: &[u8]) -> Response {
    Response::ok("text/plain", body.to_vec())
}

enum Does {
    Sends(Vec<u8>),
    /// A signal ends the read, as on Linux a stop and a continue do to one with a time limit.
    Interrupts,
    /// Something of the test's happens before the client goes on.
    Meanwhile(Box<dyn FnOnce()>),
}

/// A client that keeps its own time. Each thing it does comes some time after the one before, and
/// is its own read, so a request split here is read split. After the last it is silent.
struct Scripted {
    began: Instant,
    now: Cell<Instant>,
    read_limit: Cell<Duration>,
    write_limit: Cell<Duration>,
    does: VecDeque<(Duration, Does)>,
    /// How long it takes over each piece it is sent.
    takes: Duration,
    got: Vec<u8>,
}

impl Scripted {
    fn new(does: impl IntoIterator<Item = (Duration, Does)>) -> Scripted {
        let now = Instant::now();
        Scripted {
            began: now,
            now: Cell::new(now),
            read_limit: Cell::new(Duration::MAX),
            write_limit: Cell::new(Duration::MAX),
            does: does.into_iter().collect(),
            takes: Duration::ZERO,
            got: Vec::new(),
        }
    }

    /// One that sends each of `parts` at once, each a read of its own.
    fn split(parts: &[&[u8]]) -> Scripted {
        Scripted::new(parts.iter().map(|p| sends(0, p)))
    }

    /// What `shared` answers it, all told.
    fn asks(mut self, shared: &Shared) -> (String, Duration) {
        let _ = handle(&mut self, shared);
        let took = self.now.get() - self.began;
        (String::from_utf8(self.got).unwrap(), took)
    }

    /// Lets `wait` pass, or `limit` of it and the error a socket gives then.
    fn pass(&self, wait: Duration, limit: Duration) -> io::Result<()> {
        self.now.set(self.now.get() + wait.min(limit));
        if wait > limit {
            return Err(ErrorKind::WouldBlock.into());
        }
        Ok(())
    }
}

fn sends(after: u64, bytes: &[u8]) -> (Duration, Does) {
    (ms(after), Does::Sends(bytes.to_vec()))
}

impl Read for Scripted {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let limit = self.read_limit.get();
        assert!(limit < Duration::MAX, "a read with no limit");
        loop {
            let Some((after, does)) = self.does.pop_front() else {
                self.pass(Duration::MAX, limit)?;
                unreachable!("a silent client is waited for no longer than the limit");
            };
            self.pass(after, limit)?;
            match does {
                Does::Sends(mut bytes) => {
                    let n = bytes.len().min(buf.len());
                    buf[..n].copy_from_slice(&bytes[..n]);
                    let rest = bytes.split_off(n);
                    if !rest.is_empty() {
                        self.does.push_front((Duration::ZERO, Does::Sends(rest)));
                    }
                    return Ok(n);
                }
                Does::Interrupts => return Err(ErrorKind::Interrupted.into()),
                Does::Meanwhile(happens) => happens(),
            }
        }
    }
}

impl Write for Scripted {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.pass(self.takes, self.write_limit.get())?;
        self.got.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Client for Scripted {
    fn now(&self) -> Instant {
        self.now.get()
    }

    fn read_within(&self, within: Duration) -> io::Result<()> {
        self.read_limit.set(within);
        Ok(())
    }

    fn write_within(&self, within: Duration) -> io::Result<()> {
        self.write_limit.set(within);
        Ok(())
    }

    fn written(&self) -> io::Result<()> {
        Ok(())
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

/// The status of a head sent in `parts` for the view.
fn split_status(parts: &[&[u8]]) -> u16 {
    let shared = shared(vec![Route::file("/view", "text/html", VIEW)]);
    status(&Scripted::split(parts).asks(&shared).0)
}

/// A cookie line at its cap counts the same whether the blank line comes with it or after it.
#[test]
fn a_cookie_line_at_its_cap_is_taken_however_it_is_split() {
    // `Cookie: a=` and the value, without the line break: 4096 is the cap.
    for (n, want) in [(4096, 200), (4097, 431)] {
        let line = format!("Cookie: a={}", "c".repeat(n - "Cookie: a=".len()));
        let head = format!("GET /view HTTP/1.1\r\n{HERE}{line}\r\n");
        let whole = format!("{head}\r\n");
        assert_eq!(split_status(&[whole.as_bytes()]), want, "{n} whole");
        assert_eq!(split_status(&[head.as_bytes(), b"\r\n"]), want, "{n} split");
    }
}

/// A name that could still be `Cookie` is not held against the header cap while it arrives.
#[test]
fn a_head_at_the_cap_is_taken_when_a_cookie_name_is_split() {
    let start = format!("GET /view HTTP/1.1\r\n{HERE}X-Pad: ");
    // With the line break before the cookie, exactly the cap of 1024 bytes besides cookies.
    let head = format!("{start}{}\r\nCook", "a".repeat(1022 - start.len()));
    assert_eq!(split_status(&[head.as_bytes(), b"ie: a=1\r\n\r\n"]), 200);
}

#[test]
fn a_head_just_inside_the_cap_is_taken_however_it_is_split() {
    let start = format!("GET /view HTTP/1.1\r\n{HERE}X-Pad: ");
    // The head, without its blank line, is exactly the cap of 1024 bytes.
    let head = format!("{start}{}", "a".repeat(1024 - start.len()));
    assert_eq!(head.len(), 1024);
    let head = format!("{head}\r\n");
    assert_eq!(split_status(&[head.as_bytes(), b"\r\n"]), 200);
}

/// The blank line cut at each of its four bytes, for a head and for a cookie line at the cap and
/// one byte past it.
#[test]
fn a_blank_line_is_found_however_it_is_split() {
    let start = format!("GET /view HTTP/1.1\r\n{HERE}");
    let head = |n: usize| format!("{start}X-Pad: {}", "a".repeat(n - start.len() - 7));
    let jar = |n: usize| format!("{start}Cookie: a={}", "c".repeat(n - "Cookie: a=".len()));
    for (raw, want) in [
        (head(1024), 200),
        (head(1025), 431),
        (jar(4096), 200),
        (jar(4097), 431),
    ] {
        for cut in 0..=4 {
            let (before, after) = b"\r\n\r\n".split_at(cut);
            let first = [raw.as_bytes(), before].concat();
            assert_eq!(split_status(&[&first, after]), want, "cut at {cut}");
        }
    }
}

/// A header line every 100 ms: each comes soon, the whole never does within 400 ms.
#[test]
fn a_dripped_header_is_dropped() {
    let shared = shared(vec![Route::file("/view", "text/html", VIEW)]);
    let request = |lines: usize| {
        let drip = (0..lines).map(|_| sends(100, b"X-Drip: a\r\n"));
        [sends(0, b"GET /view HTTP/1.1\r\n")]
            .into_iter()
            .chain(drip)
            .chain([sends(0, format!("{HERE}\r\n").as_bytes())])
    };
    let (answer, took) = Scripted::new(request(15)).asks(&shared);
    assert_eq!(answer, "", "a slow header was answered");
    assert_eq!(took, ms(400));
    assert_eq!(status(&Scripted::new(request(3)).asks(&shared).0), 200);
}

/// A body of ten bytes for `path`, one every 80 ms.
fn dripped(path: &str) -> Scripted {
    let head = format!(
        "POST {path} HTTP/1.1\r\n{HERE}Authorization: Bearer {LIVE}\r\nContent-Length: 10\r\n\r\n"
    );
    let drip = (0..10).map(|_| sends(80, b"x"));
    Scripted::new([sends(0, head.as_bytes())].into_iter().chain(drip))
}

#[test]
fn a_dripped_session_body_is_dropped() {
    let shared = shared(vec![
        Route::change("/change", BODY_CAP, echoed),
        Route::launch("/session", echoed),
    ]);
    // Each byte comes within the body wait, so a change takes the drip whole.
    let (answer, _) = dripped("/change").asks(&shared);
    assert_eq!((status(&answer), body(&answer)), (200, "xxxxxxxxxx"));
    // The launch route's body must be whole within the header deadline, 400 ms.
    let (answer, took) = dripped("/session").asks(&shared);
    assert_eq!((answer.as_str(), took), ("", ms(400)));
    // Sent at once, it is taken.
    let whole = format!("POST /session HTTP/1.1\r\n{HERE}Content-Length: 4\r\n\r\ncode");
    let (answer, _) = Scripted::split(&[whole.as_bytes()]).asks(&shared);
    assert_eq!((status(&answer), body(&answer)), (200, "code"));
}

/// A read that a signal ends is tried again, in the middle of a head and of a body.
#[test]
fn a_read_a_signal_ends_is_tried_again() {
    let shared = shared(vec![Route::launch("/session", echoed)]);
    let whole = format!("POST /session HTTP/1.1\r\n{HERE}Content-Length: 4\r\n\r\ncode");
    for cut in [20, whole.len() - 2] {
        let (first, rest) = whole.as_bytes().split_at(cut);
        let does = [
            sends(0, first),
            (ms(100), Does::Interrupts),
            sends(100, rest),
        ];
        let (answer, _) = Scripted::new(does).asks(&shared);
        assert!(
            answer.starts_with("HTTP/1.1 200"),
            "cut at {cut}: {answer:?}"
        );
        assert_eq!(body(&answer), "code", "cut at {cut}");
    }
}

/// The write limit is for each piece a client takes, not for the whole answer.
#[test]
fn a_slow_but_steady_reader_gets_it_all() {
    const BIG: &[u8] = &[b'a'; 1024 * 1024];
    let shared = shared(vec![Route::file("/big", "text/plain", BIG)]);
    let asks = format!("GET /big HTTP/1.1\r\n{HERE}\r\n");
    let reader = |takes| Scripted {
        takes: ms(takes),
        ..Scripted::split(&[asks.as_bytes()])
    };
    let (answer, took) = reader(200).asks(&shared);
    assert_eq!(status(&answer), 200);
    assert_eq!(body(&answer).len(), BIG.len());
    assert!(took > ms(10_000), "{took:?}");
    // One that takes longer over a piece is dropped at the limit.
    let (answer, took) = reader(301).asks(&shared);
    assert_eq!((answer.as_str(), took), ("", ms(300)));
}

/// The server's end of a real socket, which keeps what the system took to send and how the writing
/// ended. What a client can still read once it was dropped is the system's to say, and on Windows
/// may be nothing.
struct Kept {
    stream: TcpStream,
    sent: Vec<u8>,
    failed: Option<ErrorKind>,
}

impl Read for Kept {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.stream.read(buf)
    }
}

impl Write for Kept {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let wrote = self.stream.write(buf);
        match &wrote {
            Ok(n) => self.sent.extend_from_slice(&buf[..*n]),
            Err(e) => self.failed = Some(e.kind()),
        }
        wrote
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

impl Client for Kept {
    fn now(&self) -> Instant {
        self.stream.now()
    }

    fn read_within(&self, within: Duration) -> io::Result<()> {
        self.stream.read_within(within)
    }

    fn write_within(&self, within: Duration) -> io::Result<()> {
        self.stream.write_within(within)
    }

    fn written(&self) -> io::Result<()> {
        self.stream.written()
    }
}

/// A real socket whose client takes nothing: the write gives up at its limit and the connection is
/// let go. Were it not, this would never return.
#[test]
fn a_slow_reader_is_dropped() {
    let big: &'static [u8] = Box::leak(vec![b'a'; 64 * 1024 * 1024].into_boxed_slice());
    let shared = shared(vec![Route::file("/big", "text/plain", big)]);
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let mut stalled = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let mut kept = Kept {
        stream: listener.accept().unwrap().0,
        sent: Vec::new(),
        failed: None,
    };
    // Asks for far more than the buffers hold, and takes none of it.
    stalled
        .write_all(format!("GET /big HTTP/1.1\r\n{HERE}\r\n").as_bytes())
        .unwrap();
    handle(&mut kept, &shared).unwrap();
    // A write past its limit, as Unix and as Windows say it.
    assert!(
        matches!(
            kept.failed,
            Some(ErrorKind::WouldBlock | ErrorKind::TimedOut)
        ),
        "{:?}",
        kept.failed
    );
    let sent = String::from_utf8(kept.sent).unwrap();
    assert_eq!(status(&sent), 200);
    let sent = body(&sent).len();
    assert!(sent > 0, "none of the body was sent");
    assert!(sent < big.len(), "all of it was sent");
}

/// A head that comes whole only after the drop is asked nothing of: not even its session.
#[test]
fn a_head_that_ends_after_the_drop_asks_for_no_session() {
    let asked = Arc::new(AtomicUsize::new(0));
    let counting = Arc::clone(&asked);
    let mut shared = shared(vec![Route::alive("/alive")]);
    shared.sessions = Box::new(move |_| {
        counting.fetch_add(1, Ordering::SeqCst);
        Some("proof".to_string())
    });
    let shared = Arc::new(shared);
    let dropped = Arc::clone(&shared);
    let head = format!("POST /alive HTTP/1.1\r\n{HERE}");
    let rest = format!("Authorization: Bearer {LIVE}\r\n\r\n");
    let whole = [head.as_bytes(), rest.as_bytes()];
    assert_eq!(status(&Scripted::split(&whole).asks(&shared).0), 200);
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    let drops = Does::Meanwhile(Box::new(move || *dropped.open.write().unwrap() = false));
    let does = [
        sends(0, whole[0]),
        (Duration::ZERO, drops),
        sends(0, whole[1]),
    ];
    assert_eq!(Scripted::new(does).asks(&shared).0, "");
    assert_eq!(asked.load(Ordering::SeqCst), 1);
}

/// A drop on another thread finds a change running and waits: the change is let go only once the
/// drop has found it, and ends first.
#[test]
fn a_running_change_has_finished_when_the_host_is_dropped() {
    let (begins, begun) = channel();
    let (lets_go, let_go) = channel::<()>();
    let (ends, ended) = channel();
    let (let_go, change_ends) = (Mutex::new(let_go), ends.clone());
    let change = Route::change("/change", 10, move |body| {
        begins.send(()).unwrap();
        let_go.lock().unwrap().recv().unwrap();
        change_ends.send("the change").unwrap();
        echoed(body)
    });
    let shared = Arc::new(shared(vec![change]));
    let asked = Arc::clone(&shared);
    let changing = thread::spawn(move || {
        let raw = format!(
            "POST /change HTTP/1.1\r\n{HERE}Authorization: Bearer {LIVE}\r\nContent-Length: 1\r\n\r\nx"
        );
        Scripted::split(&[raw.as_bytes()]).asks(&asked).0
    });
    begun.recv().unwrap();
    let (waits, waiting) = channel();
    let host = Host {
        port: shared.port,
        stop: Arc::default(),
        shared: Arc::clone(&shared),
        accepting: None,
        waits: Box::new(move || waits.send(()).unwrap()),
    };
    let dropping = thread::spawn(move || {
        drop(host);
        ends.send("the drop").unwrap();
    });
    waiting
        .recv()
        .expect("the drop did not wait for the change");
    lets_go.send(()).unwrap();
    dropping.join().unwrap();
    assert!(
        !*shared.open.read().unwrap(),
        "the host was dropped and is still open"
    );
    assert_eq!(status(&changing.join().unwrap()), 200);
    let order: Vec<_> = ended.try_iter().collect();
    assert_eq!(order, ["the change", "the drop"]);
}
