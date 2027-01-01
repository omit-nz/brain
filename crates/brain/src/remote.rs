//! `brain remote`: reaching this person's brain from a web chat app that takes remote MCP
//! connectors (claude.ai first), while the notes stay on this computer.
//!
//! `brain remote on` serves HTTP on `127.0.0.1` only, for as long as it runs. A tunnel the person
//! owns carries it to the public HTTPS address they name with `--url`. It answers the protected
//! resource metadata (RFC 9728) and the authorization server metadata (RFC 8414), which say where
//! a connector signs in.
//!
//! A request names the public host or loopback, and its Origin, if any, is allowed. Its headers,
//! then its whole body (at most `BODY`), each arrive within `read_time`, and a connection lasts
//! `connection_life`, plus the answering of a request then in hand, so neither a stalled client
//! nor one that reads no reply keeps its place; one past `CONNECTIONS` is closed unanswered.

use std::convert::Infallible;
use std::io::Write as _;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Lock, Privacy, write_atomic};
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::{Body as _, Bytes, Incoming};
use hyper::header::{self, HeaderValue};
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite};

use crate::config::Config;

/// The port on `127.0.0.1` a tunnel forwards to, unless `--port` names another.
pub const PORT: u16 = 8787;
/// Held while a remote connection is served, and freed by the system however the process ends.
const LOCK: &str = "remote.lock";
/// Left by `brain remote off` for the serving process to find.
const STOP: &str = "remote.stop";

/// The largest request body taken.
const BODY: usize = 16 * 1024;
/// Connections open at once; one more is closed unanswered.
const CONNECTIONS: usize = 32;
/// How long after a failed accept the next is tried, so an error that stays does not spin.
const ACCEPT_PAUSE: Duration = Duration::from_millis(100);

/// How long a request's headers, and then its whole body, may take to arrive. A test shortens it.
fn read_time() -> Duration {
    crate::daemon::test_ms("BRAIN_TEST_REMOTE_READ_MS").unwrap_or(Duration::from_secs(10))
}

/// How long one connection lasts, however busy. A test shortens it.
fn connection_life() -> Duration {
    crate::daemon::test_ms("BRAIN_TEST_REMOTE_LIFE_MS").unwrap_or(Duration::from_secs(5 * 60))
}

/// What `brain remote on` was asked for.
pub struct On {
    /// The public HTTPS address the person's own tunnel serves, origin only.
    pub url: String,
    pub port: u16,
}

/// Serves until `brain remote off`, Ctrl-C or the end of the process.
pub fn on(dirs: &Dirs, on: On) -> anyhow::Result<()> {
    anyhow::ensure!(
        Config::find(dirs)?.is_some(),
        "brain is not set up on this computer yet; run brain setup first"
    );
    let host = origin_host(&on.url)?;
    let Some(_held) = Lock::try_acquire(&dirs.data.join(LOCK))? else {
        anyhow::bail!("brain remote is already running; brain remote off stops it");
    };
    brain_platform::fs::remove(&dirs.data.join(STOP))?;
    let base = format!("https://{host}");
    let app = Arc::new(App {
        resource: format!("{base}/mcp"),
        origins: vec![base.clone()],
        hosts: vec![host, "127.0.0.1".into(), "localhost".into()],
        base,
    });
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let listener = runtime
        .block_on(tokio::net::TcpListener::bind(SocketAddr::from((
            Ipv4Addr::LOCALHOST,
            on.port,
        ))))
        .with_context(|| format!("listening on 127.0.0.1:{}", on.port))?;
    // No claim that it answers there: whether the tunnel carries it is not known here.
    // Written, never printed: a closed standard output must not fail a server that ran well.
    let mut out = std::io::stdout();
    let _ = writeln!(out, "brain's address is {}", app.resource);
    let _ = writeln!(
        out,
        "It listens on http://{}, where your tunnel forwards.",
        listener.local_addr()?
    );
    let _ = writeln!(out, "Stop with Ctrl-C or brain remote off.");
    let _ = out.flush();
    let served = runtime.block_on(serve(listener, app, &dirs.data));
    brain_platform::fs::remove(&dirs.data.join(STOP))?;
    let _ = writeln!(out, "brain is no longer reachable remotely.");
    served
}

/// Whether a `brain remote on` serves this brain now.
pub fn serving(dirs: &Dirs) -> bool {
    Lock::is_held(&dirs.data.join(LOCK))
}

/// Asks the serving process to stop and waits for it.
pub fn off(dirs: &Dirs) -> anyhow::Result<String> {
    let lock = dirs.data.join(LOCK);
    let said = if Lock::is_held(&lock) {
        let until = Instant::now() + Duration::from_secs(10);
        while Lock::is_held(&lock) {
            anyhow::ensure!(
                Instant::now() < until,
                "brain remote did not stop within 10 seconds; stop it where it runs"
            );
            // Looked at each time round: an `on` that has just taken the lock removes what it finds.
            if !dirs.data.join(STOP).is_file() {
                write_atomic(&dirs.data, Path::new(STOP), b"stop\n", Privacy::Private)?;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        "brain is no longer reachable remotely."
    } else {
        "brain was not reachable remotely."
    };
    brain_platform::fs::remove(&dirs.data.join(STOP))?;
    Ok(said.to_string())
}

pub fn status(dirs: &Dirs) -> String {
    if serving(dirs) {
        // The lock says it runs, not that a tunnel reaches it.
        "brain remote is running; brain remote off stops it.".into()
    } else {
        "brain is not reachable remotely.".into()
    }
}

/// The host of `https://host` with nothing after it: the address an app is given, port 443 alone.
fn origin_host(url: &str) -> anyhow::Result<String> {
    let rest = url
        .strip_prefix("https://")
        .context("the address must start with https://")?;
    let host = rest.strip_suffix('/').unwrap_or(rest).to_ascii_lowercase();
    let host = host.strip_suffix(":443").unwrap_or(&host).to_string();
    anyhow::ensure!(
        host_ok(&host),
        "the address must be https:// and a host name only, with no port, path or query (claude.ai reaches port 443 alone)"
    );
    Ok(host)
}

/// A host name: labels of letters, digits and `-`, none empty and none led or ended by `-`.
fn host_ok(name: &str) -> bool {
    name.split('.').all(|label| {
        !label.is_empty()
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    })
}

/// The name a `Host` header gives, without its port.
fn host_name(host: &str) -> &str {
    match host.rsplit_once(':') {
        Some((name, port))
            if port.bytes().all(|b| b.is_ascii_digit())
                && (port.is_empty() || port.parse::<u16>().is_ok()) =>
        {
            name
        }
        _ => host,
    }
}

struct App {
    base: String,
    resource: String,
    /// The host names a request may name: the public one and this computer's own.
    hosts: Vec<String>,
    /// The origins a browser may send a request from.
    origins: Vec<String>,
}

type Body = BoxBody<Bytes, Infallible>;

/// The one value of a header: `Some(None)` where it is not sent, and `None` where it is sent twice
/// or is not text, since judging the first of two would let the second pass unread.
fn only<B>(req: &Request<B>, name: header::HeaderName) -> Option<Option<&str>> {
    let mut all = req.headers().get_all(name).iter();
    match (all.next(), all.next()) {
        (None, _) => Some(None),
        (Some(one), None) => one.to_str().ok().map(Some),
        _ => None,
    }
}

fn reply(status: StatusCode, content_type: &'static str, body: impl Into<Bytes>) -> Response<Body> {
    let mut r = Response::new(Full::new(body.into()).boxed());
    *r.status_mut() = status;
    let h = r.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    r
}

fn json_reply(status: StatusCode, v: &Value) -> Response<Body> {
    reply(status, "application/json", v.to_string())
}

/// The path is served, by the methods `allow` names alone.
fn not_allowed(allow: &'static str) -> Response<Body> {
    let mut r = reply(
        StatusCode::METHOD_NOT_ALLOWED,
        "text/plain",
        "method not allowed",
    );
    r.headers_mut()
        .insert(header::ALLOW, HeaderValue::from_static(allow));
    r
}

/// A refusal after which the connection is closed, since what is left of its body is unread.
fn closing(status: StatusCode, said: &'static str) -> Response<Body> {
    let mut r = reply(status, "text/plain", said);
    r.headers_mut()
        .insert(header::CONNECTION, HeaderValue::from_static("close"));
    r
}

/// A request's whole body: at most `most` bytes, all of it within `read_time`. A refusal is its
/// status and what it says, for `closing`.
async fn read(body: Incoming, most: usize) -> Result<Bytes, (StatusCode, &'static str)> {
    const TOO_LARGE: (StatusCode, &str) = (StatusCode::PAYLOAD_TOO_LARGE, "request too large");
    // A length declared past the cap is refused before a byte of it is asked for.
    if body.size_hint().lower() > most as u64 {
        return Err(TOO_LARGE);
    }
    match tokio::time::timeout(read_time(), Limited::new(body, most).collect()).await {
        Ok(Ok(body)) => Ok(body.to_bytes()),
        Ok(Err(e)) if e.is::<LengthLimitError>() => Err(TOO_LARGE),
        Ok(Err(_)) => Err((StatusCode::BAD_REQUEST, "the request was cut off")),
        Err(_) => Err((
            StatusCode::REQUEST_TIMEOUT,
            "the request took too long to arrive",
        )),
    }
}

impl App {
    fn metadata_resource(&self) -> Value {
        json!({
            "resource": self.resource,
            "authorization_servers": [self.base],
            "bearer_methods_supported": ["header"],
            "resource_name": "brain",
        })
    }

    fn metadata_server(&self) -> Value {
        json!({
            "issuer": self.base,
            "authorization_endpoint": format!("{}/authorize", self.base),
            "token_endpoint": format!("{}/token", self.base),
            "registration_endpoint": format!("{}/register", self.base),
            "response_types_supported": ["code"],
            "response_modes_supported": ["query"],
            "grant_types_supported": ["authorization_code", "refresh_token"],
            "token_endpoint_auth_methods_supported": ["none"],
            "code_challenge_methods_supported": ["S256"],
            "authorization_response_iss_parameter_supported": true,
        })
    }

    /// The request names the public host or this computer, so a page that rebinds a name of its
    /// own to `127.0.0.1` reaches nothing.
    /// A request line that names a host of its own is held to the same list (RFC 9112, 3.2.2).
    fn host_allowed<B>(&self, req: &Request<B>) -> bool {
        let ours = |named: &str| {
            let name = host_name(named);
            self.hosts.iter().any(|a| a.eq_ignore_ascii_case(name))
        };
        only(req, header::HOST).flatten().is_some_and(ours)
            && req.uri().authority().is_none_or(|a| ours(a.as_str()))
    }

    /// A browser's Origin, when one is sent, is one this server allows.
    fn origin_allowed<B>(&self, req: &Request<B>) -> bool {
        only(req, header::ORIGIN).is_some_and(|sent| {
            sent.is_none_or(|o| self.origins.iter().any(|a| a.eq_ignore_ascii_case(o)))
        })
    }

    async fn route(self: Arc<Self>, req: Request<Incoming>) -> Response<Body> {
        if !self.host_allowed(&req) {
            return closing(StatusCode::FORBIDDEN, "host not allowed");
        }
        if !self.origin_allowed(&req) {
            return closing(StatusCode::FORBIDDEN, "origin not allowed");
        }
        let (parts, body) = req.into_parts();
        if let Err((status, said)) = read(body, BODY).await {
            return closing(status, said);
        }
        // Not built for a refused method.
        let metadata: fn(&App) -> Value = match parts.uri.path() {
            "/.well-known/oauth-protected-resource"
            | "/.well-known/oauth-protected-resource/mcp" => App::metadata_resource,
            "/.well-known/oauth-authorization-server" | "/.well-known/openid-configuration" => {
                App::metadata_server
            }
            _ => return reply(StatusCode::NOT_FOUND, "text/plain", "not found"),
        };
        // hyper sends a HEAD the headers alone.
        match parts.method {
            Method::GET | Method::HEAD => json_reply(StatusCode::OK, &metadata(&self)),
            _ => not_allowed("GET, HEAD"),
        }
    }
}

/// Answers one connection until it closes. After `life`, a request `route` is answering is let
/// finish, however long it takes; then what is left has `read` to arrive and be taken, and the
/// connection is dropped, whatever it holds.
async fn converse<F: Future<Output = Response<Body>>>(
    stream: impl AsyncRead + AsyncWrite + Unpin,
    route: impl Fn(Request<Incoming>) -> F,
    read: Duration,
    life: Duration,
) {
    // Whether `route` is at work on a request; HTTP/1.1 is one at a time.
    let (answering, mut answered) = tokio::sync::watch::channel(false);
    let service = hyper::service::service_fn(|req| {
        answering.send_replace(true);
        let answer = route(req);
        let answering = answering.clone();
        async move {
            let response = answer.await;
            answering.send_replace(false);
            Ok::<_, Infallible>(response)
        }
    });
    let connection = hyper::server::conn::http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(read)
        .serve_connection(TokioIo::new(stream), service);
    tokio::pin!(connection);
    if tokio::time::timeout(life, connection.as_mut())
        .await
        .is_err()
    {
        connection.as_mut().graceful_shutdown();
        tokio::select! {
            _ = connection.as_mut() => return,
            _ = answered.wait_for(|answering| !answering) => {}
        }
        let _ = tokio::time::timeout(read, connection).await;
    }
}

/// Answers connections until a stop is asked for.
async fn serve(
    listener: tokio::net::TcpListener,
    app: Arc<App>,
    data: &Path,
) -> anyhow::Result<()> {
    let open = Arc::new(tokio::sync::Semaphore::new(CONNECTIONS));
    let mut look = tokio::time::interval(Duration::from_millis(250));
    let stop = data.join(STOP);
    let ctrl_c = tokio::signal::ctrl_c();
    tokio::pin!(ctrl_c);
    // Whether the failure to take a connection has been said since one was last taken.
    let mut said = false;
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let stream = match accepted {
                    Ok((stream, _)) => {
                        said = false;
                        stream
                    }
                    // Out of file descriptors, or a connection reset before it was taken: the
                    // server goes on, and tries the next after a pause.
                    Err(e) => {
                        if !said {
                            // Not `eprintln!`, which panics where stderr is closed.
                            let _ = writeln!(
                                std::io::stderr(),
                                "brain remote: a connection could not be taken: {e}"
                            );
                            said = true;
                        }
                        tokio::time::sleep(ACCEPT_PAUSE).await;
                        continue;
                    }
                };
                let Ok(permit) = open.clone().try_acquire_owned() else {
                    continue;
                };
                let app = app.clone();
                tokio::spawn(async move {
                    let route = move |req| {
                        let app = app.clone();
                        async move { app.route(req).await }
                    };
                    converse(stream, route, read_time(), connection_life()).await;
                    drop(permit);
                });
            }
            _ = &mut ctrl_c => return Ok(()),
            _ = look.tick() => {
                if stop.is_file() {
                    return Ok(());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A client that takes nothing is dropped, and its place goes to another.
    #[test]
    fn a_connection_whose_replies_are_never_read_is_dropped() {
        use tokio::io::AsyncWriteExt as _;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        runtime.block_on(async {
            // A pipe that holds less than one reply. Two requests: the second is waiting on the
            // first reply's way out when the connection's life ends.
            // The second delay puts the answer after the connection's life has ended.
            for delay in [0, 300] {
                let (mut client, served) = tokio::io::duplex(128);
                let get = b"GET / HTTP/1.1\r\nhost: a\r\n\r\n";
                client.write_all(&get.repeat(2)).await.unwrap();
                let route = move |_| async move {
                    tokio::time::sleep(Duration::from_millis(delay)).await;
                    reply(StatusCode::OK, "text/plain", vec![b'a'; 1024])
                };
                let short = Duration::from_millis(100);
                let ended = converse(served, route, short, short);
                let held = tokio::time::timeout(Duration::from_secs(5), ended).await;
                assert!(held.is_ok(), "still held after {delay} ms");
            }
        });
    }

    /// A request being answered when the connection's life ends is answered, however long after.
    #[test]
    fn a_request_being_answered_is_not_cut_by_the_connections_life() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        runtime.block_on(async {
            let (mut client, served) = tokio::io::duplex(4096);
            let get = b"GET / HTTP/1.1\r\nhost: a\r\n\r\n";
            client.write_all(get).await.unwrap();
            let route = |_| async {
                tokio::time::sleep(Duration::from_millis(500)).await;
                reply(StatusCode::OK, "text/plain", "done")
            };
            let short = Duration::from_millis(100);
            let mut got = Vec::new();
            let (_, read) = tokio::join!(
                converse(served, route, short, short),
                client.read_to_end(&mut got)
            );
            read.unwrap();
            let got = String::from_utf8_lossy(&got);
            assert!(got.ends_with("done"), "{got:?}");
        });
    }

    #[test]
    fn only_an_https_origin_on_port_443_is_an_address() {
        assert_eq!(
            origin_host("https://Brain.Example/").unwrap(),
            "brain.example"
        );
        assert_eq!(origin_host("https://a.example:443").unwrap(), "a.example");
        for bad in [
            "http://a.example",
            "https://a.example:8443",
            "https://a.example/mcp",
            "https://a.example/?k=v",
            "https://user@a.example",
            "https://",
            "https://.",
            "https://..",
            "https://a..b",
            "https://a.example.",
            "https://-a.example",
            "https://a-.example",
        ] {
            assert!(origin_host(bad).is_err(), "{bad}");
        }
    }
}
