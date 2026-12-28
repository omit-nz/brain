//! The web host: views served on loopback to the person's own browser. Hand written HTTP/1.1 over
//! `std::net`, since it needs only `GET` and `POST` on fixed routes, one request a connection,
//! with fixed caps. Every request is checked from its headers before any body is read: the Host
//! and Origin exactly, the route, its cap and its session.

mod request;
mod session;
mod views;

pub use session::Store;
pub use views::{
    Launcher, Views, answer as answer_control, clear_launch_files, read_answer, sessions, table,
};

use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, PoisonError, RwLock, TryLockError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use request::{Method, Refusal};

/// A client's connection and the time it is held to. A socket keeps real time; a test's stand in
/// keeps its own, so that a client is slow in the test and the test is not.
trait Client: Read + Write {
    fn now(&self) -> Instant;
    /// Gives up on a read that waits longer than `within`.
    fn read_within(&self, within: Duration) -> io::Result<()>;
    /// Gives up on a write that waits longer than `within`.
    fn write_within(&self, within: Duration) -> io::Result<()>;
    /// Says that nothing more is written.
    fn written(&self) -> io::Result<()>;
}

impl Client for TcpStream {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn read_within(&self, within: Duration) -> io::Result<()> {
        self.set_read_timeout(Some(within))
    }

    fn write_within(&self, within: Duration) -> io::Result<()> {
        self.set_write_timeout(Some(within))
    }

    fn written(&self) -> io::Result<()> {
        self.shutdown(Shutdown::Write)
    }
}

/// The limits every connection is held to. Tests set them in milliseconds.
#[derive(Clone, Debug)]
pub struct Limits {
    /// To send the request line and headers.
    pub header_time: Duration,
    pub header_bytes: usize,
    /// `Cookie` lines, counted on their own and not in `header_bytes`. The browser sends every
    /// cookie of `127.0.0.1`, whatever port set it, with a page or script; none is read.
    pub cookie_bytes: usize,
    /// Without a byte while a body arrives.
    pub body_idle: Duration,
    /// Without the client taking a byte while an answer is sent.
    pub write_idle: Duration,
    pub connections: usize,
    /// The launch route's body, which comes whole within `header_time`.
    pub launch_body: u64,
    /// After an answer, how long what the client still sends is read and thrown away, so that
    /// closing with it unread does not reset the connection before the answer arrives.
    pub drain: Duration,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            header_time: Duration::from_secs(10),
            header_bytes: 16 * 1024,
            cookie_bytes: 64 * 1024,
            body_idle: Duration::from_secs(10),
            write_idle: Duration::from_secs(10),
            connections: 16,
            launch_body: 1024,
            drain: Duration::from_secs(1),
        }
    }
}

/// A route's body cap unless it says more.
pub const BODY_CAP: u64 = 1024 * 1024;

/// Sent with every answer: no page of brain's can be framed, load from elsewhere, be sniffed as
/// another type, send its address on, be loaded by a page from elsewhere, or be kept.
const SECURITY: &[(&str, &str)] = &[
    (
        "Content-Security-Policy",
        "default-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'",
    ),
    ("X-Frame-Options", "DENY"),
    ("X-Content-Type-Options", "nosniff"),
    ("Referrer-Policy", "no-referrer"),
    ("Cross-Origin-Resource-Policy", "same-origin"),
    ("Cache-Control", "no-store"),
];

pub struct Response {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
}

impl Response {
    pub fn ok(content_type: &'static str, body: Vec<u8>) -> Response {
        Response {
            status: 200,
            content_type,
            body,
        }
    }

    /// A refusal, which says nothing past its status.
    pub fn refused(status: u16) -> Response {
        Response::bare(status)
    }

    fn bare(status: u16) -> Response {
        Response {
            status,
            content_type: "",
            body: Vec::new(),
        }
    }
}

type ReadFn = Box<dyn Fn() -> Response + Send + Sync>;
type ChangeFn = Box<dyn Fn(&[u8]) -> Response + Send + Sync>;

enum Answer {
    File(&'static str, &'static [u8]),
    Read(ReadFn),
    /// A `POST`. With no cap it is the launch route: no session, and a body of at most
    /// `Limits::launch_body` that comes whole within the header deadline.
    Change {
        run: ChangeFn,
        cap: Option<u64>,
    },
    /// A `POST` for a live session, with no body, answered with that session's proof.
    Alive,
}

/// One entry of the view table. A file or a read is a `GET`, a change is a `POST`, so no `GET`
/// can reach a handler that changes anything.
pub struct Route {
    path: &'static str,
    answer: Answer,
}

impl Route {
    /// A view file built into the binary. It carries no data and is served without a session.
    pub fn file(path: &'static str, content_type: &'static str, bytes: &'static [u8]) -> Route {
        Route {
            path,
            answer: Answer::File(content_type, bytes),
        }
    }

    /// A `GET` for a live session that reads. It is given nothing of the request.
    pub fn read(path: &'static str, run: impl Fn() -> Response + Send + Sync + 'static) -> Route {
        Route {
            path,
            answer: Answer::Read(Box::new(run)),
        }
    }

    /// A `POST` for a live session, with a body of at most `cap` bytes, `BODY_CAP` for most.
    pub fn change(
        path: &'static str,
        cap: u64,
        run: impl Fn(&[u8]) -> Response + Send + Sync + 'static,
    ) -> Route {
        Route {
            path,
            answer: Answer::Change {
                run: Box::new(run),
                cap: Some(cap),
            },
        }
    }

    /// The route that proves the daemon: a live session's `POST` with no body is answered with
    /// that session's proof, which no other server has seen.
    pub fn alive(path: &'static str) -> Route {
        Route {
            path,
            answer: Answer::Alive,
        }
    }

    /// The launch route: a `POST` with no session, whose body of at most `Limits::launch_body`
    /// comes whole within the header deadline.
    pub fn launch(
        path: &'static str,
        run: impl Fn(&[u8]) -> Response + Send + Sync + 'static,
    ) -> Route {
        Route {
            path,
            answer: Answer::Change {
                run: Box::new(run),
                cap: None,
            },
        }
    }
}

/// A live session's proof for its bearer token, or nothing for a token that is no live session's.
pub type Sessions = Box<dyn Fn(&str) -> Option<String> + Send + Sync>;

struct Shared {
    routes: Vec<Route>,
    sessions: Sessions,
    limits: Limits,
    port: u16,
    /// False once the host is dropped. A handler runs only under a read lock of it, so dropping
    /// waits for one that is running and lets no other start.
    open: RwLock<bool>,
}

/// A running host. Dropping it stops taking connections, waits for any handler that is running,
/// and lets no other run. A client still sending may keep its thread a moment, with nothing to
/// run.
pub struct Host {
    port: u16,
    stop: Arc<AtomicBool>,
    shared: Arc<Shared>,
    accepting: Option<JoinHandle<()>>,
    /// Called when a drop finds a handler running, just before it waits for it.
    waits: Box<dyn Fn() + Send + Sync>,
}

impl Host {
    pub fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let open = &self.shared.open;
        *match open.try_write() {
            Err(TryLockError::WouldBlock) => {
                (self.waits)();
                open.write().unwrap_or_else(PoisonError::into_inner)
            }
            Err(TryLockError::Poisoned(open)) => open.into_inner(),
            Ok(open) => open,
        } = false;
        if let Some(accepting) = self.accepting.take() {
            // Wakes the accept loop, which then sees `stop`. A connect can fail while the process
            // is out of file descriptors; then the loop is let go after `THREAD_END`: `open` is
            // false, so nothing it still holds can run. Each connect has 100 ms, as the control
            // endpoint's has, so no one connect holds the drop past `THREAD_END`.
            let address = (Ipv4Addr::LOCALHOST, self.port).into();
            end_thread(accepting, "the web host", THREAD_END, || {
                let _ = TcpStream::connect_timeout(&address, Duration::from_millis(100));
            });
        }
    }
}

/// How long a drop wakes a thread waiting for a client before it lets the thread go.
pub const THREAD_END: Duration = Duration::from_secs(10);

/// Ends `thread`, a loop waiting for a client, by calling `wake` until it has seen its stop and
/// ended, and joins it. One still running after `within` is let go, which `what` says on stderr,
/// and the caller goes on: so a drop never holds up a hand over to the next release. Whether the
/// thread ended.
pub fn end_thread(
    thread: JoinHandle<()>,
    what: &str,
    within: Duration,
    mut wake: impl FnMut(),
) -> bool {
    let tried = Instant::now();
    while !thread.is_finished() {
        if tried.elapsed() >= within {
            eprintln!("{what} did not end; going on without it");
            return false;
        }
        wake();
        thread::sleep(Duration::from_millis(10));
    }
    let _ = thread.join();
    true
}

/// One of the connections at once, given back when its thread ends, however it ends.
struct Slot(Arc<AtomicUsize>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Serves `routes` on `listener`, a loopback listener from `brain_platform::web::listen`.
pub fn serve(
    listener: TcpListener,
    routes: Vec<Route>,
    sessions: Sessions,
    limits: Limits,
) -> io::Result<Host> {
    let port = listener.local_addr()?.port();
    let shared = Arc::new(Shared {
        routes,
        sessions,
        limits,
        port,
        open: RwLock::new(true),
    });
    let stop = Arc::new(AtomicBool::new(false));
    let (stopping, serving) = (Arc::clone(&stop), Arc::clone(&shared));
    let active = Arc::new(AtomicUsize::new(0));
    let accepting = thread::Builder::new()
        .name("web host".into())
        .spawn(move || {
            for stream in listener.incoming() {
                if stopping.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(mut stream) = stream else {
                    // Out of file descriptors, say: wait rather than spin.
                    thread::sleep(Duration::from_millis(10));
                    continue;
                };
                if active.load(Ordering::SeqCst) >= serving.limits.connections {
                    // Answered without waiting, so the accept loop never stalls.
                    let _ = stream.write_within(serving.limits.write_idle);
                    answer(&mut stream, Response::bare(503), None);
                    continue;
                }
                active.fetch_add(1, Ordering::SeqCst);
                let slot = Slot(Arc::clone(&active));
                let shared = Arc::clone(&serving);
                // A thread the system refuses drops the stream and the slot with the closure.
                let _ = thread::Builder::new().spawn(move || {
                    // Given back before `stream` closes, so a client let go with no answer finds
                    // the slot free once it sees the end. An answer's end is sent before the
                    // drain, and the slot is held until that is over.
                    let _slot = slot;
                    let _ = handle(&mut stream, &shared);
                });
            }
        })?;
    Ok(Host {
        port,
        stop,
        shared,
        accepting: Some(accepting),
        waits: Box::new(|| {}),
    })
}

fn handle(stream: &mut impl Client, shared: &Shared) -> io::Result<()> {
    stream.write_within(shared.limits.write_idle)?;
    let drain = Some(shared.limits.drain);
    let deadline = stream.now() + shared.limits.header_time;
    let (head, already) = match request::read_head(stream, deadline, &shared.limits) {
        Ok(read) => read,
        Err(Refusal::Drop) => return Ok(()),
        Err(Refusal::Status(status)) => {
            answer(stream, Response::bare(status), drain);
            return Ok(());
        }
    };
    // A host dropped while the head was read asks for no session and runs nothing.
    if !*shared.open.read().unwrap_or_else(PoisonError::into_inner) {
        return Ok(());
    }
    let checked = match check(&head, shared) {
        Ok(checked) => checked,
        Err(status) => {
            answer(stream, Response::bare(status), drain);
            return Ok(());
        }
    };
    let body = match &checked {
        Checked::File(kind, bytes) => {
            answer(stream, Response::ok(kind, bytes.to_vec()), drain);
            return Ok(());
        }
        Checked::Change { length, launch, .. } => {
            let until = launch.then_some(deadline);
            let idle = shared.limits.body_idle;
            match request::read_body(stream, already, *length, until, idle) {
                Some(body) => body,
                None => return Ok(()),
            }
        }
        Checked::Read(_) | Checked::Alive(_) => Vec::new(),
    };
    // Whatever reads, changes or proves runs only while the host is open.
    let open = shared.open.read().unwrap_or_else(PoisonError::into_inner);
    if !*open {
        return Ok(());
    }
    let response = match checked {
        Checked::File(..) => return Ok(()),
        Checked::Read(run) => run(),
        Checked::Change { run, .. } => run(&body),
        Checked::Alive(proof) => {
            let said = format!("{{\"proof\":\"{proof}\"}}").into_bytes();
            Response::ok("application/json", said)
        }
    };
    drop(open);
    answer(stream, response, drain);
    Ok(())
}

/// A request that passed its checks, with what it may run.
enum Checked<'a> {
    File(&'static str, &'static [u8]),
    Read(&'a ReadFn),
    Change {
        run: &'a ChangeFn,
        cap: u64,
        length: u64,
        /// The launch route, whose body comes whole within the header deadline.
        launch: bool,
    },
    /// `/alive`, with the proof of the session that asked.
    Alive(String),
}

/// What a request may run, or the status that refuses it, from its headers alone: the form of the
/// headers, Host, Origin, then the route, its method, its session, and last the length and its
/// cap.
fn check<'a>(head: &request::Head, shared: &'a Shared) -> Result<Checked<'a>, u16> {
    let repeated = head.hosts.len() > 1
        || head.origins.len() > 1
        || head.lengths.len() > 1
        || head.authorizations.len() > 1;
    if head.transfer_encoding || repeated {
        return Err(400);
    }
    let length = match head.lengths.first() {
        None => None,
        Some(Some(length)) => Some(*length),
        Some(None) => return Err(400),
    };
    let here = format!("127.0.0.1:{}", shared.port);
    if head.hosts.first() != Some(&here) {
        return Err(421);
    }
    let origin = format!("http://{here}");
    if head.origins.iter().any(|o| *o != origin) || head.method == Method::Options {
        return Err(403);
    }
    let route = shared
        .routes
        .iter()
        .find(|r| r.path == head.path)
        .ok_or(404u16)?;
    // Asked once, and only of a route that needs a session.
    let session = || {
        head.bearer()
            .and_then(|token| (shared.sessions)(token))
            .ok_or(401u16)
    };
    let checked = match (&route.answer, &head.method) {
        (Answer::File(kind, bytes), Method::Get) => Checked::File(kind, bytes),
        (Answer::Read(run), Method::Get) => {
            session()?;
            Checked::Read(run)
        }
        (Answer::Alive, Method::Post) => Checked::Alive(session()?),
        (Answer::Change { run, cap: None }, Method::Post) => Checked::Change {
            run,
            cap: shared.limits.launch_body,
            length: 0,
            launch: true,
        },
        (
            Answer::Change {
                run,
                cap: Some(cap),
            },
            Method::Post,
        ) => {
            session()?;
            Checked::Change {
                run,
                cap: *cap,
                length: 0,
                launch: false,
            }
        }
        _ => return Err(405),
    };
    match (checked, length) {
        (Checked::Change { .. }, None) => Err(411),
        (Checked::Change { cap, .. }, Some(length)) if length > cap => Err(413),
        (
            Checked::Change {
                run, cap, launch, ..
            },
            Some(length),
        ) => Ok(Checked::Change {
            run,
            cap,
            length,
            launch,
        }),
        // Nothing but a change takes a body.
        (checked, None | Some(0)) => Ok(checked),
        (_, Some(_)) => Err(400),
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        411 => "Length Required",
        413 => "Content Too Large",
        421 => "Misdirected Request",
        431 => "Request Header Fields Too Large",
        503 => "Service Unavailable",
        _ => "",
    }
}

/// Sends `response` and closes the connection, in pieces so that the write limit is for each
/// piece the client takes, not for the whole. A client that takes none within the limit is
/// dropped. With `drain`, what the client still sends is read and thrown away until it closes,
/// for at most that long, so that its unread bytes do not reset the connection first.
fn answer(stream: &mut impl Client, response: Response, drain: Option<Duration>) {
    let mut head = format!(
        "HTTP/1.1 {} {}\r\n",
        response.status,
        reason(response.status)
    );
    if !response.body.is_empty() {
        head += &format!("Content-Type: {}\r\n", response.content_type);
    }
    head += &format!("Content-Length: {}\r\n", response.body.len());
    for (name, value) in SECURITY {
        head += &format!("{name}: {value}\r\n");
    }
    head += "Connection: close\r\n\r\n";
    if stream.write_all(head.as_bytes()).is_err() {
        return;
    }
    for piece in response.body.chunks(16 * 1024) {
        if stream.write_all(piece).is_err() {
            return;
        }
    }
    if stream.written().is_err() {
        return;
    }
    let Some(within) = drain else { return };
    let until = stream.now() + within;
    let mut thrown = [0u8; 16 * 1024];
    loop {
        let left = until.saturating_duration_since(stream.now());
        if left.is_zero() || stream.read_within(left).is_err() {
            return;
        }
        match stream.read(&mut thrown) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
    }
}

#[cfg(test)]
mod tests;
