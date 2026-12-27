//! `brain remote`: reaching this person's brain from a web chat app that takes remote MCP
//! connectors (claude.ai first), while the notes stay on this computer.
//!
//! `brain remote on` serves HTTP on `127.0.0.1` only, for as long as it runs. A tunnel the person
//! owns carries it to a public HTTPS address: Tailscale Funnel, which `--tailscale` runs as a
//! child for as long, or any other they name with `--url`. It answers the protected resource
//! metadata (RFC 9728) and the authorization server metadata (RFC 8414), which say where a
//! connector signs in.
//!
//! A request names the public host or loopback, and its Origin, if any, is allowed. Its headers,
//! then its whole body (at most `BODY`), each arrive within `read_time`, and a connection lasts
//! `connection_life`, plus the answering of a request then in hand, so neither a stalled client
//! nor one that reads no reply keeps its place; one past `CONNECTIONS` is closed unanswered.

use std::convert::Infallible;
use std::ffi::OsStr;
use std::io::{Read, Write as _};
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, mpsc};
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

/// The port on `127.0.0.1` a person's own tunnel forwards to, unless `--port` names another.
const PORT: u16 = 8787;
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
/// How long Tailscale has to let a Funnel go once its client has ended, before it is said.
const FUNNEL_GONE: Duration = Duration::from_secs(2);

/// How long a request's headers, and then its whole body, may take to arrive. A test shortens it.
fn read_time() -> Duration {
    crate::daemon::test_ms("BRAIN_TEST_REMOTE_READ_MS").unwrap_or(Duration::from_secs(10))
}

/// How long one connection lasts, however busy. A test shortens it.
fn connection_life() -> Duration {
    crate::daemon::test_ms("BRAIN_TEST_REMOTE_LIFE_MS").unwrap_or(Duration::from_secs(5 * 60))
}

/// How long one `tailscale` call may take. A test shortens it.
fn tailscale_time() -> Duration {
    crate::daemon::test_ms("BRAIN_TEST_TAILSCALE_MS").unwrap_or(Duration::from_secs(5))
}

/// What `pipe` gives, read on a thread of its own, so a long answer never waits on a full one.
fn aside(mut pipe: impl Read + Send + 'static) -> mpsc::Receiver<Vec<u8>> {
    let (to, from) = mpsc::channel();
    std::thread::spawn(move || {
        let mut said = Vec::new();
        let _ = pipe.read_to_end(&mut said);
        let _ = to.send(said);
    });
    from
}

/// What `brain remote on` was asked for.
pub struct On {
    /// The public HTTPS address the person's own tunnel serves, origin only.
    pub url: Option<String>,
    /// Turn Tailscale Funnel on for the time this runs, and take the address from it.
    pub tailscale: bool,
    /// The local port; none is `PORT` with `url`, and one the system picks with `tailscale`.
    pub port: Option<u16>,
}

/// Serves until `brain remote off` or a stop signal (`brain_platform::stop`).
pub fn on(dirs: &Dirs, on: On) -> anyhow::Result<()> {
    anyhow::ensure!(
        Config::find(dirs)?.is_some(),
        "brain is not set up on this computer yet; run brain setup first"
    );
    anyhow::ensure!(
        on.url.is_some() != on.tailscale,
        "name the public address with --url, or use --tailscale, and not both"
    );
    let Some(_held) = Lock::try_acquire(&dirs.data.join(LOCK))? else {
        anyhow::bail!("brain remote is already running; brain remote off stops it");
    };
    brain_platform::fs::remove(&dirs.data.join(STOP))?;
    let tailscale = on.tailscale.then(Tailscale::find).transpose()?;
    let host = match (&on.url, &tailscale) {
        (Some(url), _) => origin_host(url)?,
        (None, Some(ts)) => ts.host()?,
        (None, None) => unreachable!("one of the two is checked above"),
    };
    if asked_off(dirs)? {
        return Ok(());
    }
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
    // A Funnel left by a crash points at a port nothing is likely to take again.
    let port = on.port.unwrap_or(if on.tailscale { 0 } else { PORT });
    let listener = runtime
        .block_on(tokio::net::TcpListener::bind(SocketAddr::from((
            Ipv4Addr::LOCALHOST,
            port,
        ))))
        .with_context(|| format!("listening on 127.0.0.1:{port}"))?;
    if let Some(ts) = &tailscale {
        ts.idle()?;
    }
    // Listened for before there is a child, so no signal ends brain and leaves it.
    let stop = {
        let _in_runtime = runtime.enter();
        brain_platform::stop::asked()?
    };
    let port = listener.local_addr()?.port();
    let forwards = if tailscale.is_some() {
        "Tailscale Funnel"
    } else {
        "your tunnel"
    };
    if asked_off(dirs)? {
        return Ok(());
    }
    let mut funnel = tailscale.map(|ts| ts.start(port)).transpose()?;
    // No claim that it answers there: whether the tunnel carries it is not known here.
    // Written, never printed: a closed standard output must not panic with a Funnel up.
    let mut out = std::io::stdout();
    let _ = writeln!(out, "brain's address is {}", app.resource);
    let _ = writeln!(
        out,
        "It listens on http://{}, where {forwards} forwards.",
        listener.local_addr()?
    );
    let _ = writeln!(out, "Stop with Ctrl-C or brain remote off.");
    let _ = out.flush();
    let served = runtime.block_on(serve(&listener, app, &dirs.data, stop, funnel.as_mut()));
    // Before a word is printed: the terminal may be what closed.
    let left = funnel.and_then(Funnel::end);
    // Held until `Funnel::end` returns, so no other program takes the port while the Funnel goes
    // down. Where it returns a warning, the port is freed all the same.
    drop(listener);
    // Its failure is told after `served`'s, and after what is left to end.
    let removed = brain_platform::fs::remove(&dirs.data.join(STOP));
    let mut out = std::io::stdout();
    let _ = writeln!(out, "brain is no longer reachable remotely.");
    if let Some(left) = left {
        let _ = writeln!(out, "{left}");
    }
    served.and(removed.map_err(Into::into))
}

/// Whether an `off` has come since the lock was taken, while there is no child to end; said, and
/// its file taken away.
fn asked_off(dirs: &Dirs) -> anyhow::Result<bool> {
    let stop = dirs.data.join(STOP);
    if !stop.is_file() {
        return Ok(false);
    }
    let _ = writeln!(std::io::stdout(), "brain is no longer reachable remotely.");
    brain_platform::fs::remove(&stop)?;
    Ok(true)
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
    if Lock::is_held(&dirs.data.join(LOCK)) {
        // The lock says it runs, not that a tunnel reaches it.
        "brain remote is running; brain remote off stops it.".into()
    } else {
        "brain is not reachable remotely.".into()
    }
}

/// The Mac app's own `tailscale`.
const TAILSCALE_APP: &str = "/Applications/Tailscale.app/Contents/MacOS/Tailscale";

/// The `tailscale` command: the one `BRAIN_TAILSCALE` names (so no test runs the real one), else
/// the Mac app's, else the first program of this platform's name on the PATH, which on a Mac may
/// be a shell script around the app's: ending that would leave its client running.
struct Tailscale(PathBuf);

impl Tailscale {
    fn find() -> anyhow::Result<Tailscale> {
        if let Some(named) = std::env::var_os("BRAIN_TAILSCALE") {
            let named = PathBuf::from(named);
            anyhow::ensure!(
                named.is_absolute() && named.is_file(),
                "Tailscale is not on this computer where BRAIN_TAILSCALE says: {}",
                named.display()
            );
            return Ok(Tailscale(named));
        }
        let path = std::env::var_os("PATH").unwrap_or_default();
        Self::installed(
            Path::new(TAILSCALE_APP),
            &path,
            brain_platform::process::runnable,
        )
            .context("Tailscale is not on this computer; install it, or name your own tunnel's address with --url")
    }

    fn installed(app: &Path, path: &OsStr, runs: impl Fn(&Path) -> bool) -> Option<Tailscale> {
        let name = format!("tailscale{}", std::env::consts::EXE_SUFFIX);
        let on_path = std::env::split_paths(path).map(|dir| dir.join(&name));
        // A path that is not full would be read against the current folder, and on Windows the
        // Mac app's, which names no drive, against the current drive.
        std::iter::once(app.to_path_buf())
            .chain(on_path)
            .find(|p| p.is_absolute() && runs(p))
            .map(Tailscale)
    }

    /// The command may be a wrapper script, which finds what it runs on the PATH.
    fn command(&self) -> Command {
        brain_platform::process::command(&self.0)
    }

    fn run(&self, args: &[&str]) -> anyhow::Result<String> {
        let limit = tailscale_time();
        let until = Instant::now() + limit;
        let late = || {
            anyhow::anyhow!(
                "tailscale {} did not answer within {limit:?}",
                args.join(" ")
            )
        };
        let mut child = self
            .command()
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("running {}", self.0.display()))?;
        let out = aside(child.stdout.take().expect("piped"));
        let err = aside(child.stderr.take().expect("piped"));
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if Instant::now() >= until {
                let _ = child.kill();
                let _ = child.wait();
                return Err(late());
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        // Something it started may hold its output after it has ended.
        let said = |from: mpsc::Receiver<Vec<u8>>| {
            from.recv_timeout(until.saturating_duration_since(Instant::now()))
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .map_err(|_| late())
        };
        let (out, err) = (said(out)?, said(err)?);
        if !status.success() {
            let why = if err.trim().is_empty() { &out } else { &err };
            let why = match why.trim() {
                "" => status.to_string(),
                said => said.to_string(),
            };
            anyhow::bail!("tailscale {} failed: {why}", args.join(" "));
        }
        Ok(out)
    }

    /// This computer's name on the tailnet, which Funnel serves.
    fn host(&self) -> anyhow::Result<String> {
        let status: Value = serde_json::from_str(&self.run(&["status", "--json"])?)
            .context("tailscale status --json did not answer in JSON")?;
        anyhow::ensure!(
            status.is_object(),
            "tailscale status --json did not answer in JSON"
        );
        anyhow::ensure!(
            status["BackendState"] == "Running",
            "Tailscale is not running on this computer; start it and sign in"
        );
        let name = status["Self"]["DNSName"]
            .as_str()
            .unwrap_or_default()
            .trim_end_matches('.')
            .to_ascii_lowercase();
        anyhow::ensure!(
            name.contains('.') && host_ok(&name),
            "Tailscale gave this computer no name; sign in to Tailscale and turn on MagicDNS and HTTPS"
        );
        Ok(name)
    }

    /// What Serve and Funnel hold on this computer, foreground sessions included.
    fn serving(&self) -> anyhow::Result<Value> {
        let said = self.run(&["funnel", "status", "--json"])?;
        match serde_json::from_str(&said) {
            Ok(held @ (Value::Object(_) | Value::Null)) => Ok(held),
            _ => anyhow::bail!("tailscale funnel status --json did not answer in JSON"),
        }
    }

    /// A Serve or Funnel already there is left alone.
    fn idle(&self) -> anyhow::Result<()> {
        let held = self.serving()?;
        let busy = held.as_object().is_some_and(|o| {
            o.values().any(|v| {
                v.as_object().is_some_and(|o| !o.is_empty())
                    || v.as_array().is_some_and(|a| !a.is_empty())
            })
        });
        anyhow::ensure!(
            !busy,
            "Tailscale already serves something on this computer, which brain leaves alone. If it is not yours, a tailscale funnel <port> process an earlier brain remote on left may hold it: end that process. Or name a tunnel of your own with --url"
        );
        Ok(())
    }

    /// Funnel on 443, to brain's `port`, in the foreground: a child in brain's own process group,
    /// so Ctrl-C and a closed terminal reach it too, and no reboot brings it back. Its standard
    /// input is closed, so no prompt holds it; what it says is the person's to read.
    fn start(self, port: u16) -> anyhow::Result<Funnel> {
        let child = self
            .command()
            .args(["funnel", &port.to_string()])
            .stdin(Stdio::null())
            .spawn()
            .with_context(|| format!("running {}", self.0.display()))?;
        Ok(Funnel {
            child,
            port,
            tailscale: self,
        })
    }
}

/// The `tailscale funnel <port>` that runs while brain serves, ended with it however it stops.
struct Funnel {
    child: Child,
    port: u16,
    tailscale: Tailscale,
}

impl Drop for Funnel {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Funnel {
    fn ended(&mut self) -> Option<ExitStatus> {
        self.child.try_wait().ok().flatten()
    }

    /// Ends the child, then says what is left for the person to end: a `tailscale` that is a
    /// wrapper script can leave the client it started running.
    fn end(self) -> Option<String> {
        let (port, tailscale) = (self.port, Tailscale(self.tailscale.0.clone()));
        drop(self);
        let until = Instant::now() + FUNNEL_GONE;
        loop {
            match tailscale.serving() {
                Ok(held) if !names_port(&held, port) => return None,
                Ok(_) if Instant::now() < until => std::thread::sleep(Duration::from_millis(100)),
                Ok(_) => {
                    return Some(format!(
                        "Tailscale Funnel still serves port {port}. End the tailscale funnel {port} process to close it."
                    ));
                }
                Err(e) => {
                    return Some(format!(
                        "Whether Tailscale Funnel still serves port {port} could not be read ({e:#}). If a tailscale funnel {port} process is running, end it."
                    ));
                }
            }
        }
    }
}

/// Whether an address anywhere in what Tailscale serves is on `port`.
fn names_port(served: &Value, port: u16) -> bool {
    let named = format!(":{port}");
    match served {
        Value::String(to) => to.match_indices(&named).any(|(at, _)| {
            let after = to[at + named.len()..].bytes().next();
            !after.is_some_and(|b| b.is_ascii_digit())
        }),
        Value::Array(all) => all.iter().any(|v| names_port(v, port)),
        Value::Object(all) => all.values().any(|v| names_port(v, port)),
        _ => false,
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

/// Answers connections until a stop is asked for, or the Funnel that carries them ends.
async fn serve(
    listener: &tokio::net::TcpListener,
    app: Arc<App>,
    data: &Path,
    asked: impl Future<Output = ()>,
    mut funnel: Option<&mut Funnel>,
) -> anyhow::Result<()> {
    let open = Arc::new(tokio::sync::Semaphore::new(CONNECTIONS));
    let mut look = tokio::time::interval(Duration::from_millis(250));
    let stop = data.join(STOP);
    tokio::pin!(asked);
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
            _ = &mut asked => return Ok(()),
            _ = look.tick() => {
                if stop.is_file() {
                    return Ok(());
                }
                if let Some(how) = funnel.as_mut().and_then(|f| f.ended()) {
                    // Ctrl-C reaches the child too, and it may be the first to end.
                    let pause = Duration::from_millis(250);
                    if tokio::time::timeout(pause, &mut asked).await.is_ok() {
                        return Ok(());
                    }
                    anyhow::bail!("tailscale funnel ended ({how}), so brain remote on stopped");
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

    #[test]
    fn the_mac_apps_own_tailscale_comes_before_the_path() {
        let dir = tempfile::tempdir().unwrap();
        let put = |name: &str| {
            write_atomic(dir.path(), Path::new(name), b"", Privacy::Private).unwrap();
            dir.path().join(name)
        };
        let native = format!("tailscale{}", std::env::consts::EXE_SUFFIX);
        let on_path = put(&native);
        let app = dir.path().join("Tailscale-app");
        let found =
            || Tailscale::installed(&app, dir.path().as_os_str(), Path::is_file).map(|t| t.0);
        assert_eq!(found(), Some(on_path.clone()));
        // The platform's own name, not another's in the same folder.
        put(if native == "tailscale" {
            "tailscale.exe"
        } else {
            "tailscale"
        });
        assert_eq!(found(), Some(on_path));
        put("Tailscale-app");
        assert_eq!(found(), Some(app.clone()));
    }

    /// `PATH` unset, an empty entry or a relative one would search the current folder.
    #[test]
    fn a_path_entry_that_is_not_a_full_path_is_not_searched() {
        let app = Path::new("no-such-app");
        let empty = std::env::join_paths(["", ""]).unwrap();
        let relative = std::env::join_paths([".", "bin"]).unwrap();
        for path in [OsStr::new(""), &empty, &relative] {
            let found = Tailscale::installed(app, path, |p| p != app).map(|t| t.0);
            assert_eq!(found, None, "{path:?}");
        }
    }

    #[test]
    fn a_tailscale_wrapper_is_kept_out_of_the_current_folder() {
        let command = Tailscale(std::env::temp_dir().join("tailscale")).command();
        let set = command
            .get_envs()
            .any(|(name, value)| name == "NoDefaultCurrentDirectoryInExePath" && value.is_some());
        assert!(set);
    }

    #[test]
    fn an_app_path_that_is_not_a_full_path_is_not_run() {
        let found = Tailscale::installed(Path::new("rel/app"), OsStr::new(""), |_| true);
        assert_eq!(found.map(|t| t.0), None);
    }

    #[test]
    fn only_a_program_of_this_platforms_name_is_run_from_the_path() {
        let dir = tempfile::tempdir().unwrap();
        let native = format!("tailscale{}", std::env::consts::EXE_SUFFIX);
        let [a, b] = ["a", "b"].map(|name| dir.path().join(name));
        let put = |folder: &Path, name: &str| {
            write_atomic(dir.path(), &folder.join(name), b"", Privacy::Private).unwrap();
            folder.join(name)
        };
        // Another platform's program, such as the Windows one WSL can run, which would forward
        // to that side's port and not to brain's.
        put(
            Path::new("a"),
            if native == "tailscale" {
                "tailscale.exe"
            } else {
                "tailscale"
            },
        );
        let path = std::env::join_paths([&a, &b]).unwrap();
        let found = |refused: Option<&Path>| {
            let runs = |p: &Path| p.is_file() && Some(p) != refused;
            Tailscale::installed(&dir.path().join("none"), &path, runs).map(|t| t.0)
        };
        assert_eq!(found(None), None);
        put(Path::new("a"), &native);
        put(Path::new("b"), &native);
        let (first, second) = (a.join(&native), b.join(&native));
        assert_eq!(found(None), Some(first.clone()));
        // One that cannot be run is passed over.
        assert_eq!(found(Some(&first)), Some(second));
    }

    #[test]
    fn a_served_port_is_found_wherever_it_is_named_and_no_longer_one_is_not() {
        let served = json!({"Foreground": {"s": {"Web": {"desk.ts.net:443": {"Handlers": {"/": {"Proxy": "http://127.0.0.1:4100/"}}}}}}});
        assert!(names_port(&served, 4100));
        assert!(!names_port(&served, 410));
        assert!(!names_port(&json!({}), 4100));
    }
}
