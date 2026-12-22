//! `brain remote`: reaching this person's brain from a web chat app that takes remote MCP
//! connectors (claude.ai first), while the notes stay on this computer.
//!
//! `brain remote on` serves HTTP on `127.0.0.1` only, for as long as it runs. A tunnel the person
//! owns carries it to a public HTTPS address: Tailscale Funnel, which `--tailscale` turns on and
//! off, or any other they name with `--url`. It answers the protected
//! resource metadata (RFC 9728) and the authorization server metadata (RFC 8414), which say where
//! a connector signs in.
//!
//! A request names the public host or loopback, and its Origin, if any, is allowed. Its headers,
//! then its whole body (at most `BODY`), each arrive within `read_time`, so a stalled client
//! holds a connection no longer; one past `CONNECTIONS` is closed unanswered.

use std::convert::Infallible;
use std::io::Write as _;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Lock, Privacy, write_atomic};
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::header::{self, HeaderValue};
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde_json::{Value, json};

use crate::config::Config;

/// The port on `127.0.0.1` a tunnel forwards to, unless `--port` names another.
pub const PORT: u16 = 8787;
/// Held while a remote connection is served, and freed by the system however the process ends.
const LOCK: &str = "remote.lock";
/// Left by `brain remote off` for the serving process to find.
const STOP: &str = "remote.stop";
/// Written while Funnel serves for brain, so `off` turns it off even after a crash.
const FUNNEL: &str = "remote.funnel";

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

/// What `brain remote on` was asked for.
pub struct On {
    /// The public HTTPS address the person's own tunnel serves, origin only.
    pub url: Option<String>,
    /// Turn Tailscale Funnel on for the time this runs, and take the address from it.
    pub tailscale: bool,
    pub port: u16,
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
        anyhow::bail!("brain is already reachable remotely; brain remote off stops it");
    };
    brain_platform::fs::remove(&dirs.data.join(STOP))?;
    let funnel = on.tailscale.then(Tailscale::find).transpose()?;
    let host = match (&on.url, &funnel) {
        (Some(url), _) => origin_host(url)?,
        (None, Some(ts)) => ts.host()?,
        (None, None) => unreachable!("one of the two is checked above"),
    };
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
    if let Some(ts) = &funnel {
        // Written first, so a Funnel left on by a crash after it starts is still turned off.
        write_atomic(&dirs.data, Path::new(FUNNEL), b"on\n", Privacy::Private)?;
        if let Err(e) = ts.start(listener.local_addr()?.port()) {
            brain_platform::fs::remove(&dirs.data.join(FUNNEL))?;
            return Err(e);
        }
    }
    let stop = {
        let _in_runtime = runtime.enter();
        brain_platform::stop::asked()?
    };
    println!("brain is reachable at {}", app.resource);
    println!("Stop with Ctrl-C or brain remote off.");
    let _ = std::io::stdout().flush();
    let served = runtime.block_on(serve(listener, app, &dirs.data, stop));
    if let Some(ts) = &funnel {
        ts.stop()?;
        brain_platform::fs::remove(&dirs.data.join(FUNNEL))?;
    }
    brain_platform::fs::remove(&dirs.data.join(STOP))?;
    println!("brain is no longer reachable remotely.");
    served
}

/// Asks the serving process to stop and waits for it; turns off a Funnel one left on.
pub fn off(dirs: &Dirs) -> anyhow::Result<String> {
    let lock = dirs.data.join(LOCK);
    let mut said = if Lock::is_held(&lock) {
        write_atomic(&dirs.data, Path::new(STOP), b"stop\n", Privacy::Private)?;
        let until = Instant::now() + Duration::from_secs(10);
        while Lock::is_held(&lock) {
            anyhow::ensure!(
                Instant::now() < until,
                "brain remote did not stop within 10 seconds; stop it where it runs"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        "brain is no longer reachable remotely.".to_string()
    } else {
        "brain was not reachable remotely.".to_string()
    };
    // A process that ended without turning its Funnel off left this behind.
    if dirs.data.join(FUNNEL).is_file() {
        Tailscale::find()?.stop()?;
        brain_platform::fs::remove(&dirs.data.join(FUNNEL))?;
        said.push_str(" Tailscale Funnel is off.");
    }
    brain_platform::fs::remove(&dirs.data.join(STOP))?;
    Ok(said)
}

pub fn status(dirs: &Dirs) -> String {
    if Lock::is_held(&dirs.data.join(LOCK)) {
        "brain is reachable remotely; brain remote off stops it.".into()
    } else {
        "brain is not reachable remotely.".into()
    }
}

/// The `tailscale` command: the one `BRAIN_TAILSCALE` names (so no test runs the real one), else
/// the first on the PATH, else the Mac app's.
struct Tailscale(PathBuf);

impl Tailscale {
    fn find() -> anyhow::Result<Tailscale> {
        if let Some(named) = std::env::var_os("BRAIN_TAILSCALE") {
            return Ok(Tailscale(PathBuf::from(named)));
        }
        let path = std::env::var_os("PATH").unwrap_or_default();
        std::env::split_paths(&path)
            .flat_map(|dir| [dir.join("tailscale"), dir.join("tailscale.exe")])
            .chain([PathBuf::from(
                "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
            )])
            .find(|p| p.is_file())
            .map(Tailscale)
            .context("Tailscale is not on this computer; install it, or name your own tunnel's address with --url")
    }

    fn run(&self, args: &[&str]) -> anyhow::Result<String> {
        let out = Command::new(&self.0)
            .args(args)
            .output()
            .with_context(|| format!("running {}", self.0.display()))?;
        anyhow::ensure!(
            out.status.success(),
            "tailscale {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// This computer's name on the tailnet, which Funnel serves.
    fn host(&self) -> anyhow::Result<String> {
        let status: Value = serde_json::from_str(&self.run(&["status", "--json"])?)
            .context("tailscale status --json did not answer in JSON")?;
        let name = status["Self"]["DNSName"]
            .as_str()
            .unwrap_or_default()
            .trim_end_matches('.')
            .to_ascii_lowercase();
        anyhow::ensure!(
            !name.is_empty()
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b)),
            "Tailscale gave this computer no name; sign in to Tailscale and turn on MagicDNS and HTTPS"
        );
        Ok(name)
    }

    /// Funnel on 443, to brain's port. A Funnel already serving something is left alone.
    fn start(&self, port: u16) -> anyhow::Result<()> {
        let serving: Value =
            serde_json::from_str(&self.run(&["funnel", "status", "--json"])?).unwrap_or_default();
        let busy = ["TCP", "Web"].iter().any(|k| {
            serving
                .get(k)
                .and_then(Value::as_object)
                .is_some_and(|o| !o.is_empty())
        });
        anyhow::ensure!(
            !busy,
            "Tailscale already serves something on this computer, which brain leaves alone; name a tunnel of your own with --url"
        );
        self.run(&["funnel", "--bg", &port.to_string()])?;
        Ok(())
    }

    fn stop(&self) -> anyhow::Result<()> {
        self.run(&["funnel", "--https=443", "off"]).map(drop)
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
        !host.is_empty()
            && host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b)),
        "the address must be https:// and a host name only, with no port, path or query (claude.ai reaches port 443 alone)"
    );
    Ok(host)
}

/// The name a `Host` header gives, without its port.
fn host_name(host: &str) -> &str {
    match host.rsplit_once(':') {
        Some((name, port)) if port.bytes().all(|b| b.is_ascii_digit()) => name,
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

fn reply(status: StatusCode, content_type: &str, body: impl Into<Bytes>) -> Response<Body> {
    let mut r = Response::new(Full::new(body.into()).boxed());
    *r.status_mut() = status;
    let h = r.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(content_type).expect("a content type"),
    );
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
    match tokio::time::timeout(read_time(), Limited::new(body, most).collect()).await {
        Ok(Ok(body)) => Ok(body.to_bytes()),
        Ok(Err(e)) if e.is::<LengthLimitError>() => {
            Err((StatusCode::PAYLOAD_TOO_LARGE, "request too large"))
        }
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
    fn host_allowed<B>(&self, req: &Request<B>) -> bool {
        let named = req
            .headers()
            .get(header::HOST)
            .and_then(|h| h.to_str().ok())
            .or_else(|| req.uri().authority().map(|a| a.as_str()));
        named.is_some_and(|h| {
            let name = host_name(h);
            self.hosts.iter().any(|a| a.eq_ignore_ascii_case(name))
        })
    }

    /// A browser's Origin, when one is sent, is one this server allows.
    fn origin_allowed<B>(&self, req: &Request<B>) -> bool {
        match req.headers().get(header::ORIGIN) {
            None => true,
            Some(o) => o
                .to_str()
                .is_ok_and(|o| self.origins.iter().any(|a| a.eq_ignore_ascii_case(o))),
        }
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
        match (&parts.method, parts.uri.path()) {
            (&Method::GET, "/.well-known/oauth-protected-resource")
            | (&Method::GET, "/.well-known/oauth-protected-resource/mcp") => {
                json_reply(StatusCode::OK, &self.metadata_resource())
            }
            (&Method::GET, "/.well-known/oauth-authorization-server")
            | (&Method::GET, "/.well-known/openid-configuration") => {
                json_reply(StatusCode::OK, &self.metadata_server())
            }
            _ => reply(StatusCode::NOT_FOUND, "text/plain", "not found"),
        }
    }
}

/// Answers connections until a stop is asked for.
async fn serve(
    listener: tokio::net::TcpListener,
    app: Arc<App>,
    data: &Path,
    asked: impl Future<Output = ()>,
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
                            eprintln!("brain remote: a connection could not be taken: {e}");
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
                    let service = hyper::service::service_fn(move |req| {
                        let app = app.clone();
                        async move { Ok::<_, Infallible>(app.route(req).await) }
                    });
                    let _ = hyper::server::conn::http1::Builder::new()
                        .timer(TokioTimer::new())
                        .header_read_timeout(read_time())
                        .serve_connection(TokioIo::new(stream), service)
                        .await;
                    drop(permit);
                });
            }
            _ = &mut asked => return Ok(()),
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
        ] {
            assert!(origin_host(bad).is_err(), "{bad}");
        }
    }
}
