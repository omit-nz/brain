//! The web host: views served on loopback to the person's own browser. Hand written HTTP/1.1 over
//! `std::net`, since it needs only `GET` and `POST` on fixed routes, one request a connection,
//! with fixed caps. Every request is checked from its headers before any body is read: the Host
//! and Origin exactly, the route, its cap and its session.

mod request;

use std::io::{self, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use request::{Method, Refusal};

/// The limits every connection is held to. Tests set them in milliseconds.
#[derive(Clone, Debug)]
pub struct Limits {
    /// To send the request line and headers.
    pub header_time: Duration,
    pub header_bytes: usize,
    /// Without a byte while a body arrives.
    pub body_idle: Duration,
    /// Without the client taking a byte while an answer is sent.
    pub write_idle: Duration,
    pub connections: usize,
    /// The launch route's body, which comes whole within `header_time`.
    pub launch_body: u64,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            header_time: Duration::from_secs(10),
            header_bytes: 16 * 1024,
            body_idle: Duration::from_secs(10),
            write_idle: Duration::from_secs(10),
            connections: 16,
            launch_body: 1024,
        }
    }
}

/// A route's body cap unless it says more.
pub const BODY_CAP: u64 = 1024 * 1024;

/// Sent with every answer: no page of brain's can be framed, load from elsewhere, be sniffed as
/// another type, send its address on, or be kept.
const SECURITY: &[(&str, &str)] = &[
    (
        "Content-Security-Policy",
        "default-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'",
    ),
    ("X-Frame-Options", "DENY"),
    ("X-Content-Type-Options", "nosniff"),
    ("Referrer-Policy", "no-referrer"),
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
    Change {
        run: ChangeFn,
        cap: u64,
        launch: bool,
    },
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

    /// A `POST` for a live session, with a body of at most `BODY_CAP` unless `cap` says more.
    pub fn change(
        path: &'static str,
        run: impl Fn(&[u8]) -> Response + Send + Sync + 'static,
    ) -> Route {
        Route {
            path,
            answer: Answer::Change {
                run: Box::new(run),
                cap: BODY_CAP,
                launch: false,
            },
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
                cap: 0,
                launch: true,
            },
        }
    }

    /// A body cap of `cap` bytes for a change.
    pub fn cap(mut self, cap: u64) -> Route {
        if let Answer::Change { cap: c, launch, .. } = &mut self.answer {
            assert!(!*launch, "the launch route's cap is in Limits");
            *c = cap;
        }
        self
    }
}

/// Whether a bearer token is a live session's.
pub type Sessions = Box<dyn Fn(&str) -> bool + Send + Sync>;

struct Shared {
    routes: Vec<Route>,
    sessions: Sessions,
    limits: Limits,
    port: u16,
}

/// A running host. Dropping it stops taking connections.
pub struct Host {
    port: u16,
    stop: Arc<AtomicBool>,
    accepting: Option<JoinHandle<()>>,
}

impl Host {
    pub fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wakes the accept loop, which then sees `stop`.
        let _ = TcpStream::connect((Ipv4Addr::LOCALHOST, self.port));
        if let Some(accepting) = self.accepting.take() {
            let _ = accepting.join();
        }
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
    });
    let stop = Arc::new(AtomicBool::new(false));
    let stopping = Arc::clone(&stop);
    let active = Arc::new(AtomicUsize::new(0));
    let accepting = thread::spawn(move || {
        for stream in listener.incoming() {
            if stopping.load(Ordering::SeqCst) {
                break;
            }
            let Ok(mut stream) = stream else { continue };
            if active.load(Ordering::SeqCst) >= shared.limits.connections {
                let _ = stream.set_write_timeout(Some(shared.limits.write_idle));
                answer(&mut stream, Response::bare(503));
                continue;
            }
            active.fetch_add(1, Ordering::SeqCst);
            let (shared, active) = (Arc::clone(&shared), Arc::clone(&active));
            thread::spawn(move || {
                let _ = handle(&mut stream, &shared);
                active.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });
    Ok(Host {
        port,
        stop,
        accepting: Some(accepting),
    })
}

fn handle(stream: &mut TcpStream, shared: &Shared) -> io::Result<()> {
    stream.set_write_timeout(Some(shared.limits.write_idle))?;
    let deadline = Instant::now() + shared.limits.header_time;
    let (head, already) = match request::read_head(stream, deadline, shared.limits.header_bytes) {
        Ok(read) => read,
        Err(Refusal::Drop) => return Ok(()),
        Err(Refusal::Status(status)) => {
            answer(stream, Response::bare(status));
            return Ok(());
        }
    };
    let response = match check(&head, shared) {
        Err(status) => Response::bare(status),
        Ok(route) => match &route.answer {
            Answer::File(kind, bytes) => Response::ok(kind, bytes.to_vec()),
            Answer::Read(run) => run(),
            Answer::Change { run, launch, .. } => {
                let length = head.lengths.first().copied().flatten().unwrap_or(0);
                let until = launch.then_some(deadline);
                let idle = shared.limits.body_idle;
                match request::read_body(stream, already, length, until, idle) {
                    Some(body) => run(&body),
                    None => return Ok(()),
                }
            }
        },
    };
    answer(stream, response);
    Ok(())
}

/// The route a request may have, or the status that refuses it, from its headers alone.
fn check<'a>(head: &request::Head, shared: &'a Shared) -> Result<&'a Route, u16> {
    if head.transfer_encoding || head.hosts.len() > 1 || head.lengths.len() > 1 {
        return Err(400);
    }
    let here = format!("127.0.0.1:{}", shared.port);
    if head.hosts.first() != Some(&here) {
        return Err(421);
    }
    let origin = format!("http://{here}");
    if head.origins.iter().any(|o| *o != origin) || head.method == Method::Options {
        return Err(403);
    }
    let length = match head.lengths.first() {
        None => None,
        Some(Some(length)) => Some(*length),
        Some(None) => return Err(400),
    };
    if head.method == Method::Get && length.is_some_and(|l| l > 0) {
        return Err(400);
    }
    let route = shared
        .routes
        .iter()
        .find(|r| r.path == head.path)
        .ok_or(404u16)?;
    let live = || {
        head.bearer
            .as_deref()
            .is_some_and(|token| (shared.sessions)(token))
    };
    match (&route.answer, &head.method) {
        (Answer::File(..), Method::Get) => Ok(route),
        (Answer::Read(_), Method::Get) if live() => Ok(route),
        (Answer::Read(_), Method::Get) => Err(401),
        (Answer::Change { cap, launch, .. }, Method::Post) => {
            let cap = if *launch {
                shared.limits.launch_body
            } else {
                *cap
            };
            match length {
                None => Err(411),
                Some(length) if length > cap => Err(413),
                Some(_) if *launch || live() => Ok(route),
                Some(_) => Err(401),
            }
        }
        _ => Err(405),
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

/// Sends `response` and closes the connection. A client that does not take it within the write
/// limit is dropped.
fn answer(stream: &mut TcpStream, response: Response) {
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
    if stream.write_all(head.as_bytes()).is_ok() && stream.write_all(&response.body).is_ok() {
        let _ = stream.shutdown(Shutdown::Write);
    }
}
