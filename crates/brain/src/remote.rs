//! `brain remote`: reaching this person's brain from a web chat app that takes remote MCP
//! connectors (claude.ai first), while the notes stay on this computer.
//!
//! `brain remote on` serves HTTP on `127.0.0.1` only, for as long as it runs. A tunnel the person
//! owns carries it to a public HTTPS address: Tailscale Funnel, which `--tailscale` runs as a
//! child for as long, or any other they name with `--url`. It answers the protected resource
//! metadata (RFC 9728) and the authorization server metadata (RFC 8414), which say where a
//! connector signs in (`signin`, with what it gives out in `auth`). `/mcp` serves the reading
//! tools to a bearer of an access token, and saving too with `--writes` (`mcp::Remote`).
//!
//! A request names the public host or loopback, and its Origin, if any, is allowed. Its headers,
//! then its whole body (at most `BODY`), each arrive within `read_time`, and a connection lasts
//! `connection_life`, plus the answering of a request then in hand, so neither a stalled client
//! nor one that reads no reply keeps its place; one past `CONNECTIONS` is closed unanswered.

mod auth;
mod signin;

use std::convert::Infallible;
use std::ffi::OsStr;
use std::io::{Read, Write as _};
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::time::{Duration, Instant};

use anyhow::Context;
use brain_platform::clock::Clock;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Lock, Privacy, write_atomic};
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::header::{self, HeaderValue};
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite};

use self::auth::{Auth, Time, show_code};
use crate::config::Config;
use crate::mcp;

/// The port on `127.0.0.1` a person's own tunnel forwards to, unless `--port` names another.
const PORT: u16 = 8787;

/// Where claude.ai, Claude Desktop and the mobile apps finish a connector's sign-in.
pub const CLAUDE_CALLBACK: &str = "https://claude.ai/api/mcp/auth_callback";

/// Held while a remote connection is served, and freed by the system however the process ends.
const LOCK: &str = "remote.lock";

/// Left by `brain remote off` for the serving process to find.
const STOP: &str = "remote.stop";

/// The largest request body taken: a sign-in step's, and an MCP request's.
const BODY: usize = 16 * 1024;

const MCP_BODY: usize = 256 * 1024;

/// MCP requests a minute for each sign-in.
const MCP_PER_MINUTE: u32 = 120;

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

/// How long `off` waits for the serving process to stop: longer than a stop takes at its worst,
/// the look for a Funnel still up (`Ended::left`) included.
const OFF_WAIT: Duration = Duration::from_secs(20);

/// How long a stop waits for the calls still running. With the wait for their records after it,
/// it is inside `OFF_WAIT`. A test shortens it.
fn stop_time() -> Duration {
    crate::daemon::test_ms("BRAIN_TEST_REMOTE_STOP_MS").unwrap_or(Duration::from_secs(3))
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
    /// Serve `capture` and `correct` too.
    pub writes: bool,
    /// Redirect addresses an app may register beside claude.ai's.
    pub redirects: Vec<String>,
}

/// Serves until `brain remote off` or a stop signal (`brain_platform::stop`).
pub fn on(dirs: &Dirs, clock: Box<dyn Clock>, on: On) -> anyhow::Result<()> {
    anyhow::ensure!(
        Config::find(dirs)?.is_some(),
        "brain is not set up on this computer yet; run brain setup first"
    );
    anyhow::ensure!(
        on.url.is_some() != on.tailscale,
        "name the public address with --url, or use --tailscale, and not both"
    );
    let mut redirects = vec![CLAUDE_CALLBACK.to_string()];
    for r in &on.redirects {
        anyhow::ensure!(
            redirect_allowed(r),
            "{r} is not an https address an app can be sent back to: it needs a host name (a full IPv4 address if it ends in a number), a port from 1 to 65535 with no leading zero if it names one, and only the characters a URI path takes (a % only before two hex digits), with no user name, query, #, ;, comma or single quote"
        );
        if !redirects.contains(r) {
            redirects.push(r.clone());
        }
    }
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
    let mut origins: Vec<String> = redirects.iter().filter_map(|r| origin_of(r)).collect();
    origins.push(base.clone());
    origins.sort();
    origins.dedup();
    let hosts = vec![host, "127.0.0.1".into(), "localhost".into()];
    let mcp = mcp::Remote::new(dirs, clock, on.writes, hosts.clone(), origins.clone())?;
    let app = Arc::new(App {
        resource: format!("{base}/mcp"),
        origins,
        hosts,
        base,
        redirects,
        writes: on.writes,
        auth: Mutex::new(Auth::new(Time::now())),
        mcp,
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
    let code = app.auth().pairing.code.clone();
    // No claim that it answers there: whether the tunnel carries it is not known here.
    // Written, never printed: a closed standard output must not panic with a Funnel up.
    let mut out = std::io::stdout();
    let _ = writeln!(out, "brain's address is {}", app.resource);
    let _ = writeln!(
        out,
        "It listens on http://{}, where {forwards} forwards.",
        listener.local_addr()?
    );
    let _ = writeln!(
        out,
        "It serves {} for as long as this runs.",
        if app.writes {
            "search, due, capture and correct"
        } else {
            "search and due, reading only"
        }
    );
    let _ = writeln!(out, "Add it as a custom connector in claude.ai.");
    let _ = writeln!(
        out,
        "Pairing code to type when it asks: {}",
        show_code(&code)
    );
    let _ = writeln!(out, "Stop with Ctrl-C or brain remote off.");
    let _ = out.flush();
    let served = runtime.block_on(serve(
        &listener,
        app.clone(),
        &dirs.data,
        stop,
        funnel.as_mut(),
    ));
    // Before a word is printed: the terminal may be what closed.
    let ended = funnel.map(Funnel::end);
    // The port is held until `Ended::left` has looked, so no other program takes it while the
    // Funnel goes down. Where that gives a warning, the port is freed all the same.
    // Waits for the calls still running, so what they record is there to be written.
    runtime.shutdown_timeout(stop_time());
    app.mcp.finish();
    // Asked only now: where the system ends a stop early, the records are already written.
    let left = ended.and_then(Ended::left);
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
        let until = Instant::now() + OFF_WAIT;
        while Lock::is_held(&lock) {
            anyhow::ensure!(
                Instant::now() < until,
                "brain remote did not stop within {} seconds; stop it where it runs",
                OFF_WAIT.as_secs()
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

    /// Ends the child. `Ended::left` then says what is left for the person to end: a `tailscale`
    /// that is a wrapper script can leave the client it started running.
    fn end(self) -> Ended {
        let ended = Ended {
            port: self.port,
            tailscale: Tailscale(self.tailscale.0.clone()),
        };
        drop(self);
        ended
    }
}

/// A Funnel whose client has been ended.
struct Ended {
    port: u16,
    tailscale: Tailscale,
}

impl Ended {
    /// What is left for the person to end.
    fn left(self) -> Option<String> {
        let Ended { port, tailscale } = self;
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
        "the address must be https:// and a host name only, with no port, path or query (claude.ai reaches port 443 alone), and a name that ends in a number must be a full IPv4 address"
    );
    Ok(host)
}

/// `https://host` of an https address with a host and no user in it, as a browser's Origin names
/// it: with no default port.
fn origin_of(url: &str) -> Option<String> {
    let host = url
        .strip_prefix("https://")?
        .split(['/', '?', '#'])
        .next()?;
    let host = host.strip_suffix(":443").unwrap_or(host);
    (!host.is_empty() && !host.contains('@'))
        .then(|| format!("https://{}", host.to_ascii_lowercase()))
}

/// Whether `--allow-redirect` may name `url`. It goes into the sign-in page's
/// Content-Security-Policy, where a query voids a source, a `*` widens it and the rest of what is
/// refused here ends it, and into a header, which takes printable ASCII alone. Its host and port
/// are as that policy spells a source (CSP3, 2.3.1): a browser drops any other, an IPv6 address
/// among them, and the sign-in could not come back.
fn redirect_allowed(url: &str) -> bool {
    // As written, since `origin_of` has dropped a `:443`; a leading zero is a port no browser's
    // origin names.
    let port = |p: &str| {
        !p.starts_with('0')
            && p.bytes().all(|b| b.is_ascii_digit())
            && p.parse::<std::num::NonZeroU16>().is_ok()
    };
    let written = url.strip_prefix("https://").unwrap_or_default();
    let written = written.split(['/', '?', '#']).next().unwrap_or_default();
    let (name, at) = match written.split_once(':') {
        Some((name, at)) => (name, Some(at)),
        None => (written, None),
    };
    origin_of(url).is_some()
        // One trailing dot aside, which a browser keeps in a name and drops from an address.
        && host_ok(
            name.strip_suffix('.')
                .filter(|bare| bare.parse::<Ipv4Addr>().is_err())
                .unwrap_or(name),
        )
        && at.is_none_or(port)
        // A `%` leads two hex digits, or the policy takes no source from it.
        && url.split('%').skip(1).all(|after| {
            after
                .get(..2)
                .is_some_and(|two| two.bytes().all(|b| b.is_ascii_hexdigit()))
        })
        && url
            .bytes()
            .all(|b| b.is_ascii_graphic() && !b"?#;,'\"<>\\^`{|}[]".contains(&b))
}

/// A host name: labels of letters, digits and `-`, none empty and none led or ended by `-`.
/// One that ends in a number is read by a browser as an IPv4 address, so it must be one in full.
fn host_ok(name: &str) -> bool {
    let last = name.rsplit('.').next().unwrap_or(name);
    let number = match last.strip_prefix("0x").or_else(|| last.strip_prefix("0X")) {
        Some(hex) => hex.bytes().all(|b| b.is_ascii_hexdigit()),
        None => !last.is_empty() && last.bytes().all(|b| b.is_ascii_digit()),
    };
    (!number || name.parse::<Ipv4Addr>().is_ok())
        && name.split('.').all(|label| {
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
    /// The origins a browser may send a request from: the address and the apps' redirects'.
    origins: Vec<String>,
    /// The redirect addresses an app may register.
    redirects: Vec<String>,
    writes: bool,
    auth: Mutex<Auth>,
    mcp: mcp::Remote,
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

fn oauth_error(status: StatusCode, error: &str, said: &str) -> Response<Body> {
    json_reply(status, &json!({"error": error, "error_description": said}))
}

fn too_many(wait: Duration) -> Response<Body> {
    let mut r = oauth_error(
        StatusCode::TOO_MANY_REQUESTS,
        "slow_down",
        "too many requests; wait and try again",
    );
    r.headers_mut()
        .insert(header::RETRY_AFTER, retry_after(wait));
    r
}

/// The bearer token of a request, taken off it: the token is brain's own and goes no further.
fn bearer(headers: &mut header::HeaderMap) -> Option<String> {
    let sent = headers.remove(header::AUTHORIZATION)?;
    let sent = sent.to_str().ok()?;
    let (scheme, token) = sent.split_once(' ')?;
    scheme
        .eq_ignore_ascii_case("bearer")
        .then(|| token.trim().to_string())
}

fn retry_after(wait: Duration) -> HeaderValue {
    // Rounded up: a try at the second named must find room.
    let secs = wait.as_secs() + u64::from(wait.subsec_nanos() > 0);
    HeaderValue::from(secs.max(1))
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
    fn auth(&self) -> MutexGuard<'_, Auth> {
        self.auth.lock().unwrap_or_else(PoisonError::into_inner)
    }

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

    /// A browser's Origin, when one is sent, is one this server allows: only its own for the
    /// sign-in form, which no app's page has a reason to post.
    fn origin_allowed<B>(&self, req: &Request<B>) -> bool {
        let form = req.method() == Method::POST && req.uri().path() == "/authorize";
        let allowed = if form {
            std::slice::from_ref(&self.base)
        } else {
            &self.origins
        };
        only(req, header::ORIGIN).is_some_and(|sent| {
            sent.is_none_or(|o| allowed.iter().any(|a| a.eq_ignore_ascii_case(o)))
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
        if parts.uri.path() == "/mcp" {
            return self.mcp(parts, body).await;
        }
        let body = match read(body, BODY).await {
            Ok(body) => body,
            Err((status, said)) => return closing(status, said),
        };
        // Not built for a refused method.
        let metadata: fn(&App) -> Value = match parts.uri.path() {
            "/register" => {
                return match parts.method {
                    Method::POST => self.register(&body),
                    _ => not_allowed("POST"),
                };
            }
            "/authorize" => {
                return match parts.method {
                    Method::GET | Method::HEAD => {
                        self.authorize_page(parts.uri.query().unwrap_or_default())
                    }
                    Method::POST => self.authorize(&body),
                    _ => not_allowed("GET, HEAD, POST"),
                };
            }
            "/token" => {
                return match parts.method {
                    Method::POST => self.token(&body),
                    _ => not_allowed("POST"),
                };
            }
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

    fn unauthorized(&self, presented: bool) -> Response<Body> {
        let said = "sign in to brain first";
        // A request with no token is told no error code (RFC 6750, 3.1).
        let (mut r, error) = if presented {
            (
                oauth_error(StatusCode::UNAUTHORIZED, "invalid_token", said),
                ", error=\"invalid_token\"",
            )
        } else {
            (reply(StatusCode::UNAUTHORIZED, "text/plain", said), "")
        };
        r.headers_mut().insert(
            header::WWW_AUTHENTICATE,
            HeaderValue::from_str(&format!(
                "Bearer resource_metadata=\"{}/.well-known/oauth-protected-resource/mcp\"{error}",
                self.base
            ))
            .expect("an ascii header"),
        );
        r
    }

    /// An MCP request: a live access token, within its sign-in's share of the minute, before the
    /// body is read.
    async fn mcp(&self, mut parts: hyper::http::request::Parts, body: Incoming) -> Response<Body> {
        let Some(token) = bearer(&mut parts.headers) else {
            return self.unauthorized(false);
        };
        let now = Time::now();
        let app = {
            let mut auth = self.auth();
            let Some((app, family)) = auth.admits(&token, now) else {
                return self.unauthorized(true);
            };
            // By sign-in, so a refresh starts no new share.
            let key = format!("mcp {family}");
            if let Err(wait) = auth.limits.take(&key, MCP_PER_MINUTE, now.mono) {
                return too_many(wait);
            }
            app
        };
        let body = match read(body, MCP_BODY).await {
            Ok(body) => body,
            Err((status, said)) => return closing(status, said),
        };
        let mut r = (self.mcp)
            .handle(Request::from_parts(parts, Full::new(body)), app)
            .await;
        let h = r.headers_mut();
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        h.insert(
            "x-content-type-options",
            HeaderValue::from_static("nosniff"),
        );
        r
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
                app.auth().run_out(Time::now());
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

    #[test]
    fn retry_after_is_never_sooner_than_the_wait() {
        assert_eq!(retry_after(Duration::from_millis(40_900)), "41");
        assert_eq!(retry_after(Duration::from_secs(40)), "40");
        assert_eq!(retry_after(Duration::ZERO), "1");
    }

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

    /// `off` waits long enough for a stop at its worst: a Funnel still served up to its last
    /// `tailscale` call, then calls to wait for and their records to write.
    #[test]
    fn off_waits_longer_than_a_stop_takes() {
        let funnel = FUNNEL_GONE + tailscale_time();
        // The look for a stop, and the look at the Funnel's end.
        let polls = Duration::from_millis(250 + 100);
        assert!(polls + funnel + stop_time() + crate::calls::LAST_WAIT < OFF_WAIT);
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
        let said = origin_host("https://127.1").unwrap_err().to_string();
        assert!(said.contains("a full IPv4 address"), "{said}");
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

    #[test]
    fn an_origin_is_an_https_host_with_no_user() {
        assert_eq!(
            origin_of("https://App.Example/cb?x#y").as_deref(),
            Some("https://app.example")
        );
        for bad in [
            "http://app.example/cb",
            "https:///cb",
            "https://u@app.example/",
        ] {
            assert_eq!(origin_of(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_redirect_to_allow_is_an_https_address_with_nothing_that_ends_a_header() {
        assert!(redirect_allowed("https://app.example:8443/oauth/callback"));
        assert!(redirect_allowed("https://app.example:65535/cb"));
        assert!(redirect_allowed("https://app.example.:443/cb"));
        assert!(redirect_allowed("https://127.0.0.1:8443/cb"));
        assert!(redirect_allowed("https://1.app.example/c%20d%2Fe"));
        let refused = [
            "http://app.example/cb",
            "https:///cb",
            "https://:443/cb",
            "https://127.1/cb",
            "https://2130706433/cb",
            "https://0x7f.0.0.1/cb",
            "https://app.0x1f/cb",
            "https://127.0.0.1../cb",
            "https://127.0.0.1./cb",
            "https://app.example/c%zz",
            "https://app.example/c%2",
            "https://app.example/c%",
            "https://*.example/cb",
            "https://[::1]:8443/cb",
            "https://[foo]/cb",
            "https://:8443/cb",
            "https://app.example:/cb",
            "https://app.example:bar/cb",
            "https://app.example:+80/cb",
            "https://app.example:65536/cb",
            "https://app.example:0/cb",
            "https://app.example:0443/cb",
            "https://app.example:08443/cb",
            "https://app.example:8443:443/cb",
            "https://a..b/cb",
            "https://.a.example/cb",
            "https://a.example../cb",
            "https://u@app.example/cb",
            "https://u:p@app.example/cb",
            "https://app.example/cb?x=1",
            "https://app.example/cb'x",
            "https://app.example/caf\u{e9}",
            "https://app.example/cb\u{7f}x",
            "https://app.example/cb#x",
            "https://app.example/c b",
            "https://app.example/cb;x",
            "https://app.example/cb,x",
            "https://app.example/cb\nx",
            "https://app.example/cb\"x",
            "https://app.example/<cb>",
            "https://app.example/c\\b",
            "https://app.example/c^b",
            "https://app.example/c`b",
            "https://app.example/{cb}",
            "https://app.example/c|b",
            "https://app.example/[cb]",
        ];
        let taken: Vec<_> = refused.iter().filter(|r| redirect_allowed(r)).collect();
        assert!(taken.is_empty(), "{taken:?}");
    }

    #[test]
    fn a_bearer_token_is_taken_off_the_request() {
        let mut headers = header::HeaderMap::new();
        headers.insert(header::AUTHORIZATION, HeaderValue::from_static("Bearer t"));
        headers.append(header::AUTHORIZATION, HeaderValue::from_static("Bearer u"));
        assert_eq!(bearer(&mut headers).as_deref(), Some("t"));
        assert!(headers.is_empty());
        headers.insert(header::AUTHORIZATION, HeaderValue::from_static("Basic t"));
        assert_eq!(bearer(&mut headers), None);
        // A scheme is named in any case (RFC 9110, 11.1).
        for sent in ["BEARER v", "bEaReR v"] {
            headers.insert(header::AUTHORIZATION, HeaderValue::from_static(sent));
            assert_eq!(bearer(&mut headers).as_deref(), Some("v"), "{sent}");
        }
    }
}
