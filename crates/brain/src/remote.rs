//! `brain remote`: reaching this person's brain from a web chat app that takes remote MCP
//! connectors (claude.ai first), while the notes stay on this computer.
//!
//! `brain remote on` serves HTTP on `127.0.0.1` only, for as long as it runs. A tunnel the person
//! owns carries it to a public HTTPS address: Tailscale Funnel, which `--tailscale` runs as a
//! child for as long, or any other they name with `--url`. It answers the protected resource
//! metadata (RFC 9728) and the authorization server metadata (RFC 8414), which say where a
//! connector signs in.
//!
//! The sign-in is the smallest authorization server the connector specs ask for: dynamic client
//! registration (RFC 7591) for the redirect addresses the person allows, and the authorization
//! code grant with PKCE S256 behind a pairing code this command prints on the person's own
//! screen, so the address alone opens nothing and no secret is ever part of it. `/token` trades
//! a code for an access token (an hour) and a refresh token that rotates; both are held in this
//! process alone, as SHA-256 digests, so stopping it signs every app out. `/mcp` serves the
//! reading tools to a bearer of an access token, and saving too with `--writes` (`mcp::Remote`).
//!
//! A request names the public host or loopback, and its Origin, if any, is allowed. Its headers,
//! then its whole body (at most `BODY`), each arrive within `read_time`, so a stalled client
//! holds a connection no longer; one past `CONNECTIONS` is closed unanswered.

use std::collections::HashMap;
use std::convert::Infallible;
use std::ffi::OsStr;
use std::io::Write as _;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::Context;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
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
use sha2::{Digest, Sha256};

use crate::config::Config;
use crate::mcp::{self, Signed};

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
/// MCP requests a minute for each access token.
const MCP_PER_MINUTE: u32 = 120;
/// Connections open at once; one more is closed unanswered.
const CONNECTIONS: usize = 32;
/// How long a pairing code works, and an authorization code after it.
const PAIRING_LIFE: Duration = Duration::from_secs(10 * 60);
const CODE_LIFE: Duration = Duration::from_secs(60);
const ACCESS_LIFE: Duration = Duration::from_secs(60 * 60);
/// Refresh tokens kept at once, the oldest dropped past it.
const GRANTS: usize = 64;
/// Wrong pairing codes before the code is replaced with a new one on the person's screen.
const WRONG_CODES: u8 = 5;
/// The most apps registered at once, so registering cannot fill memory.
const CLIENTS: usize = 32;
/// Calls a minute for each sign-in step, in all, and for the refreshes of each sign-in.
const SIGN_IN_PER_MINUTE: u32 = 20;
const MINUTE: Duration = Duration::from_secs(60);
/// How long after a failed accept the next is tried, so an error that stays does not spin.
const ACCEPT_PAUSE: Duration = Duration::from_millis(100);
/// How long Tailscale has to let a Funnel go once its client has ended, before it is said.
const FUNNEL_GONE: Duration = Duration::from_secs(2);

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
            "{r} is not an https address an app can be sent back to: it needs a host, and plain ASCII with no user name, query, #, white space, ;, comma or single quote"
        );
        redirects.push(r.clone());
    }
    let Some(_held) = Lock::try_acquire(&dirs.data.join(LOCK))? else {
        anyhow::bail!("brain is already reachable remotely; brain remote off stops it");
    };
    brain_platform::fs::remove(&dirs.data.join(STOP))?;
    let tailscale = on.tailscale.then(Tailscale::find).transpose()?;
    let host = match (&on.url, &tailscale) {
        (Some(url), _) => origin_host(url)?,
        (None, Some(ts)) => ts.host()?,
        (None, None) => unreachable!("one of the two is checked above"),
    };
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
        auth: Mutex::new(Auth::new(Instant::now())),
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
    // Listened for before there is a child, so no signal ends brain and leaves it.
    let stop = {
        let _in_runtime = runtime.enter();
        brain_platform::stop::asked()?
    };
    let port = listener.local_addr()?.port();
    let mut funnel = tailscale.map(|ts| ts.start(port)).transpose()?;
    let code = app.auth().pairing.code.clone();
    println!("brain is reachable at {}", app.resource);
    println!(
        "It serves {} for as long as this runs.",
        if app.writes {
            "search, due, capture and correct"
        } else {
            "search and due, reading only"
        }
    );
    println!("Add it as a custom connector in claude.ai.");
    println!("Pairing code to type when it asks: {}", show_code(&code));
    println!("Stop with Ctrl-C or brain remote off.");
    let _ = std::io::stdout().flush();
    let served = runtime.block_on(serve(
        listener,
        app.clone(),
        &dirs.data,
        stop,
        funnel.as_mut(),
    ));
    // Before a word is printed: the terminal may be what closed.
    let left = funnel.and_then(Funnel::end);
    app.mcp.finish();
    brain_platform::fs::remove(&dirs.data.join(STOP))?;
    let mut out = std::io::stdout();
    let _ = writeln!(out, "brain is no longer reachable remotely.");
    if let Some(left) = left {
        let _ = writeln!(out, "{left}");
    }
    served
}

/// Asks the serving process to stop and waits for it.
pub fn off(dirs: &Dirs) -> anyhow::Result<String> {
    let lock = dirs.data.join(LOCK);
    let said = if Lock::is_held(&lock) {
        write_atomic(&dirs.data, Path::new(STOP), b"stop\n", Privacy::Private)?;
        let until = Instant::now() + Duration::from_secs(10);
        while Lock::is_held(&lock) {
            anyhow::ensure!(
                Instant::now() < until,
                "brain remote did not stop within 10 seconds; stop it where it runs"
            );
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
        "brain is reachable remotely; brain remote off stops it.".into()
    } else {
        "brain is not reachable remotely.".into()
    }
}

/// The Mac app's own `tailscale`.
const TAILSCALE_APP: &str = "/Applications/Tailscale.app/Contents/MacOS/Tailscale";

/// The `tailscale` command: the one `BRAIN_TAILSCALE` names (so no test runs the real one), else
/// the Mac app's, else the first on the PATH, which on a Mac may be a shell script around the
/// app's: ending that would leave its client running.
struct Tailscale(PathBuf);

impl Tailscale {
    fn find() -> anyhow::Result<Tailscale> {
        if let Some(named) = std::env::var_os("BRAIN_TAILSCALE") {
            return Ok(Tailscale(PathBuf::from(named)));
        }
        let path = std::env::var_os("PATH").unwrap_or_default();
        Self::installed(Path::new(TAILSCALE_APP), &path)
            .context("Tailscale is not on this computer; install it, or name your own tunnel's address with --url")
    }

    fn installed(app: &Path, path: &OsStr) -> Option<Tailscale> {
        let on_path = std::env::split_paths(path)
            .flat_map(|dir| [dir.join("tailscale"), dir.join("tailscale.exe")]);
        std::iter::once(app.to_path_buf())
            .chain(on_path)
            .find(|p| p.is_file())
            .map(Tailscale)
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

    /// What Serve and Funnel hold on this computer, foreground sessions included.
    fn serving(&self) -> anyhow::Result<Value> {
        serde_json::from_str(&self.run(&["funnel", "status", "--json"])?)
            .context("tailscale funnel status --json did not answer in JSON")
    }

    /// Funnel on 443, to brain's `port`, in the foreground: a child in brain's own process group,
    /// so Ctrl-C and a closed terminal reach it too, and no reboot brings it back. Its standard
    /// input is closed, so no prompt holds it; what it says is the person's to read. A Serve or
    /// Funnel already there is left alone.
    fn start(self, port: u16) -> anyhow::Result<Funnel> {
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
        let child = Command::new(&self.0)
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
        !host.is_empty()
            && host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b)),
        "the address must be https:// and a host name only, with no port, path or query (claude.ai reaches port 443 alone)"
    );
    Ok(host)
}

/// `https://host` of an https address with a host and no user in it.
fn origin_of(url: &str) -> Option<String> {
    let host = url
        .strip_prefix("https://")?
        .split(['/', '?', '#'])
        .next()?;
    (!host.is_empty() && !host.contains('@'))
        .then(|| format!("https://{}", host.to_ascii_lowercase()))
}

/// Whether `--allow-redirect` may name `url`. It goes into the sign-in page's
/// Content-Security-Policy, where a query voids a source, a `*` widens it and the rest of what is
/// refused here ends it, and into a header, which takes printable ASCII alone.
fn redirect_allowed(url: &str) -> bool {
    let host = |b: u8| b.is_ascii_alphanumeric() || b".-:[]".contains(&b);
    origin_of(url).is_some_and(|o| {
        let named = &o["https://".len()..];
        !named.starts_with(':') && named.bytes().all(host)
    }) && url
        .bytes()
        .all(|b| b.is_ascii_graphic() && !b"?#;,'".contains(&b))
}

/// A resource as RFC 8707 compares it: scheme and host in lower case, no default port, no
/// trailing slash.
fn canonical(resource: &str) -> String {
    let (scheme, rest) = resource.split_once("://").unwrap_or(("", resource));
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let host = host.to_ascii_lowercase();
    let host = host.strip_suffix(":443").unwrap_or(&host);
    format!(
        "{}://{host}{}",
        scheme.to_ascii_lowercase(),
        path.trim_end_matches('/')
    )
}

fn random_bytes() -> [u8; 32] {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("the system's random source");
    bytes
}

fn new_token() -> String {
    URL_SAFE_NO_PAD.encode(random_bytes())
}

/// What a token or code is kept as, so a copy of memory holds none that works.
fn digest(token: &str) -> String {
    Sha256::digest(token.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Letters and digits that cannot be read as one another.
const CODE_LETTERS: &[u8] = b"ABCDEFGHJKMNPQRSTVWXYZ23456789";

fn new_pairing_code() -> String {
    let mut code = String::new();
    while code.len() < 8 {
        for b in random_bytes() {
            // Below the largest multiple of the alphabet, so every letter is as likely.
            if (b as usize) < 256 - 256 % CODE_LETTERS.len() && code.len() < 8 {
                code.push(CODE_LETTERS[b as usize % CODE_LETTERS.len()] as char);
            }
        }
    }
    code
}

fn show_code(code: &str) -> String {
    format!("{}-{}", &code[..4], &code[4..])
}

/// What a person typed, as a code compares: case, spaces and the dash dropped.
fn typed_code(typed: &str) -> String {
    typed
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// Equal without saying, by its time, how much of it was.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

struct Client {
    name: String,
    redirects: Vec<String>,
    registered: Instant,
    /// Whether it ever got a token, after which no other app takes its place.
    signed_in: bool,
}

struct Pairing {
    code: String,
    until: Instant,
    wrong: u8,
}

/// PKCE S256 (RFC 7636): the challenge is the base64url SHA-256 of the verifier.
fn pkce_matches(verifier: &str, challenge: &str) -> bool {
    (43..=128).contains(&verifier.len())
        && verifier
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
        && same(
            &URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())),
            challenge,
        )
}

/// An authorization code given out, kept by its digest until it is used or runs out, with what
/// the request that earns it must repeat.
struct Code {
    client: String,
    redirect: String,
    challenge: String,
    /// The resource the sign-in named, canonical; `None` when it named none.
    resource: Option<String>,
    until: Instant,
}

/// What a token request carries, as the token endpoint reads it.
struct Redeem<'a> {
    code: &'a str,
    client: &'a str,
    redirect: &'a str,
    verifier: &'a str,
    resource: Option<String>,
}

/// An access token's life, its app and the sign-in it came from.
struct Access {
    until: Instant,
    app: Signed,
    family: String,
}

/// A refresh token's app, the sign-in it came from (its family) and when it was made.
struct Grant {
    app: Signed,
    family: String,
    made: Instant,
}

/// Counts in fixed windows, per key.
#[derive(Default)]
struct Limits(HashMap<String, (Instant, u32)>);

impl Limits {
    /// `Err` with the wait when `key` has had `most` in the window.
    fn take(&mut self, key: &str, most: u32, now: Instant) -> Result<(), Duration> {
        if self.0.len() > 1_000 {
            self.0
                .retain(|_, (start, _)| now.duration_since(*start) < MINUTE);
        }
        let (start, used) = self.0.entry(key.to_string()).or_insert((now, 0));
        if now.duration_since(*start) >= MINUTE {
            *start = now;
            *used = 0;
        }
        if *used >= most {
            return Err(MINUTE.saturating_sub(now.duration_since(*start)));
        }
        *used += 1;
        Ok(())
    }
}

/// Every sign-in this process gave out.
struct Auth {
    clients: HashMap<String, Client>,
    pairing: Pairing,
    codes: HashMap<String, Code>,
    access: HashMap<String, Access>,
    refresh: HashMap<String, Grant>,
    /// Refresh tokens already traded, by digest, with their family: one shown again is stolen
    /// or replayed, and ends the family.
    used: HashMap<String, (String, Instant)>,
    limits: Limits,
}

impl Auth {
    fn new(now: Instant) -> Auth {
        Auth {
            clients: HashMap::new(),
            pairing: Pairing {
                code: new_pairing_code(),
                until: now + PAIRING_LIFE,
                wrong: 0,
            },
            codes: HashMap::new(),
            access: HashMap::new(),
            refresh: HashMap::new(),
            used: HashMap::new(),
            limits: Limits::default(),
        }
    }

    /// A fresh pairing code, said on the person's screen, never anywhere else.
    fn next_code(&mut self, now: Instant) {
        self.pairing = Pairing {
            code: new_pairing_code(),
            until: now + PAIRING_LIFE,
            wrong: 0,
        };
        println!(
            "Pairing code for the next app: {}",
            show_code(&self.pairing.code)
        );
        let _ = std::io::stdout().flush();
    }

    /// Checks a typed pairing code. The right one is used up, and one past its life or too many
    /// wrong ones replace it.
    fn pair(&mut self, typed: &str, now: Instant) -> bool {
        if now >= self.pairing.until {
            println!("The pairing code ran out.");
            self.next_code(now);
            return false;
        }
        if same(&typed_code(typed), &self.pairing.code) {
            self.next_code(now);
            return true;
        }
        self.pairing.wrong += 1;
        if self.pairing.wrong >= WRONG_CODES {
            println!("Too many wrong pairing codes; that one no longer works.");
            self.next_code(now);
        }
        false
    }

    /// A one-time code for the sign-in `asked`, kept with what its trade must repeat.
    fn issue(&mut self, asked: &Asked, now: Instant) -> String {
        let code = new_token();
        self.codes.retain(|_, c| c.until > now);
        self.codes.insert(
            digest(&code),
            Code {
                client: asked.client.clone(),
                redirect: asked.redirect.clone(),
                challenge: asked.challenge.clone(),
                resource: asked.resource.clone(),
                until: now + CODE_LIFE,
            },
        );
        code
    }

    /// Tokens for a code, which is used up whatever the answer: only for the same app, redirect
    /// and resource, with the verifier of its challenge, within its life.
    fn redeem(&mut self, r: &Redeem<'_>, now: Instant) -> Option<Value> {
        let code = self.codes.remove(&digest(r.code))?;
        let good = code.until > now
            && code.client == r.client
            && code.redirect == r.redirect
            && code.resource == r.resource
            && pkce_matches(r.verifier, &code.challenge);
        if !good {
            return None;
        }
        self.clients.get_mut(r.client)?.signed_in = true;
        let app = Signed {
            client: code.client,
            origin: origin_of(&code.redirect)?,
        };
        Some(self.tokens(app, &new_token(), now))
    }

    /// The sign-in a refresh token not yet used came from.
    fn family(&self, refresh: &str) -> Option<String> {
        let grant = self.refresh.get(&digest(refresh))?;
        Some(grant.family.clone())
    }

    /// New tokens for `refresh`, which is used up: only for its own app. A token traded before
    /// ends its whole family, every refresh and access token of that sign-in.
    fn rotate(&mut self, refresh: &str, client: &str, now: Instant) -> Option<Value> {
        let key = digest(refresh);
        if let Some((family, _)) = self.used.get(&key).cloned() {
            self.refresh.retain(|_, g| g.family != family);
            self.access.retain(|_, a| a.family != family);
            return None;
        }
        if self.refresh.get(&key)?.app.client != client {
            return None;
        }
        let grant = self.refresh.remove(&key)?;
        if self.used.len() >= 4 * GRANTS
            && let Some(oldest) = (self.used.iter())
                .min_by_key(|(_, (_, at))| *at)
                .map(|(k, _)| k.clone())
        {
            self.used.remove(&oldest);
        }
        self.used.insert(key, (grant.family.clone(), now));
        Some(self.tokens(grant.app, &grant.family, now))
    }

    /// The app `token` was given to, while it is a live access token.
    fn admits(&self, token: &str, now: Instant) -> Option<Signed> {
        (self.access.get(&digest(token)))
            .filter(|a| a.until > now)
            .map(|a| a.app.clone())
    }

    fn tokens(&mut self, app: Signed, family: &str, now: Instant) -> Value {
        let access = new_token();
        let refresh = new_token();
        self.access.retain(|_, a| a.until > now);
        self.access.insert(
            digest(&access),
            Access {
                until: now + ACCESS_LIFE,
                app: app.clone(),
                family: family.to_string(),
            },
        );
        if self.refresh.len() >= GRANTS
            && let Some(oldest) = (self.refresh.iter())
                .min_by_key(|(_, g)| g.made)
                .map(|(k, _)| k.clone())
        {
            self.refresh.remove(&oldest);
        }
        self.refresh.insert(
            digest(&refresh),
            Grant {
                app,
                family: family.to_string(),
                made: now,
            },
        );
        json!({
            "access_token": access,
            "token_type": "Bearer",
            "expires_in": ACCESS_LIFE.as_secs(),
            "refresh_token": refresh,
        })
    }

    /// Registers an app under a new id. Past `CLIENTS` it takes the place of the oldest that
    /// never got a token, and is refused when every one has.
    fn register(&mut self, name: String, redirects: Vec<String>, now: Instant) -> Option<String> {
        if self.clients.len() >= CLIENTS {
            let oldest = (self.clients.iter())
                .filter(|(_, c)| !c.signed_in)
                .min_by_key(|(_, c)| c.registered)
                .map(|(id, _)| id.clone())?;
            self.clients.remove(&oldest);
            self.codes.retain(|_, c| c.client != oldest);
        }
        let id = new_token();
        let client = Client {
            name,
            redirects,
            registered: now,
            signed_in: false,
        };
        self.clients.insert(id.clone(), client);
        Some(id)
    }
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
    /// The origins a browser may send a request from: the address and the apps' redirects'.
    origins: Vec<String>,
    /// The redirect addresses an app may register.
    redirects: Vec<String>,
    writes: bool,
    auth: Mutex<Auth>,
    mcp: mcp::Remote,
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

fn oauth_error(status: StatusCode, error: &str, said: &str) -> Response<Body> {
    json_reply(status, &json!({"error": error, "error_description": said}))
}

fn too_many(wait: Duration) -> Response<Body> {
    let mut r = oauth_error(
        StatusCode::TOO_MANY_REQUESTS,
        "slow_down",
        "too many requests; wait and try again",
    );
    r.headers_mut().insert(
        header::RETRY_AFTER,
        HeaderValue::from(wait.as_secs().max(1)),
    );
    r
}

fn form(bytes: &[u8]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for (k, v) in form_urlencoded::parse(bytes) {
        // A name given twice is refused by keeping neither.
        if out.insert(k.to_string(), v.to_string()).is_some() {
            out.insert(k.to_string(), String::new());
        }
    }
    out
}

fn escape_html(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// A sign-in page, which no other page can frame. Its form posts to this server, which answers
/// with a redirect to one of `to`, the allowed callbacks: Chromium holds that redirect to
/// `form-action` too, so each is named there.
fn page(status: StatusCode, inner: &str, to: &[String]) -> Response<Body> {
    let mut r = reply(
        status,
        "text/html; charset=utf-8",
        format!(
            "<!doctype html><html><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\"><title>brain</title></head><body style=\"font-family:system-ui;max-width:32em;margin:3em auto;padding:0 1em\">{inner}</body></html>"
        ),
    );
    let form_action = std::iter::once("'self'")
        .chain(to.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(" ");
    let h = r.headers_mut();
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_str(&format!(
            "default-src 'none'; style-src 'unsafe-inline'; form-action {form_action}; frame-ancestors 'none'"
        ))
        .expect("an origin is ascii"),
    );
    // Not no-referrer: a browser then posts the form with `Origin: null`, which is refused.
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
    r
}

/// The bearer token of a request, taken off it: the token is brain's own and goes no further.
fn bearer(headers: &mut header::HeaderMap) -> Option<String> {
    let sent = headers.remove(header::AUTHORIZATION)?;
    let sent = sent.to_str().ok()?;
    let token = (sent.strip_prefix("Bearer ")).or_else(|| sent.strip_prefix("bearer "))?;
    Some(token.trim().to_string())
}

fn refused_page(said: &str) -> Response<Body> {
    page(
        StatusCode::BAD_REQUEST,
        &format!("<p>{}</p>", escape_html(said)),
        &[],
    )
}

/// What an authorization request carries, checked against the registered app.
struct Asked {
    client: String,
    redirect: String,
    state: Option<String>,
    challenge: String,
    /// The resource it named, canonical, kept with the code.
    resource: Option<String>,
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

    /// The refusal when a sign-in step has been asked too often this minute.
    fn refused(&self, step: &str) -> Option<Response<Body>> {
        self.auth()
            .limits
            .take(step, SIGN_IN_PER_MINUTE, Instant::now())
            .err()
            .map(too_many)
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

    /// A browser's Origin, when one is sent, is one this server allows: only its own for the
    /// sign-in form, which no app's page has a reason to post.
    fn origin_allowed<B>(&self, req: &Request<B>) -> bool {
        let form = req.method() == Method::POST && req.uri().path() == "/authorize";
        let allowed = if form {
            std::slice::from_ref(&self.base)
        } else {
            &self.origins
        };
        match req.headers().get(header::ORIGIN) {
            None => true,
            Some(o) => o
                .to_str()
                .is_ok_and(|o| allowed.iter().any(|a| a.eq_ignore_ascii_case(o))),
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
        if parts.uri.path() == "/mcp" {
            return self.mcp(parts, body).await;
        }
        let body = match read(body, BODY).await {
            Ok(body) => body,
            Err((status, said)) => return closing(status, said),
        };
        match (&parts.method, parts.uri.path()) {
            (&Method::GET, "/.well-known/oauth-protected-resource")
            | (&Method::GET, "/.well-known/oauth-protected-resource/mcp") => {
                json_reply(StatusCode::OK, &self.metadata_resource())
            }
            (&Method::GET, "/.well-known/oauth-authorization-server")
            | (&Method::GET, "/.well-known/openid-configuration") => {
                json_reply(StatusCode::OK, &self.metadata_server())
            }
            (&Method::POST, "/register") => self.register(&body),
            (&Method::GET, "/authorize") => {
                let query = form(parts.uri.query().unwrap_or_default().as_bytes());
                match self.asked(&query) {
                    Ok(asked) => self.pairing_page(&query, &asked, None),
                    Err(said) => refused_page(&said),
                }
            }
            (&Method::POST, "/authorize") => self.authorize(&form(&body)),
            (&Method::POST, "/token") => self.token(&form(&body)),
            _ => reply(StatusCode::NOT_FOUND, "text/plain", "not found"),
        }
    }

    fn unauthorized(&self, presented: bool) -> Response<Body> {
        let mut r = oauth_error(
            StatusCode::UNAUTHORIZED,
            "invalid_token",
            "sign in to brain first",
        );
        let error = if presented {
            ", error=\"invalid_token\""
        } else {
            ""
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

    /// An MCP request: a live access token, within its minute's share, before the body is read.
    async fn mcp(&self, mut parts: hyper::http::request::Parts, body: Incoming) -> Response<Body> {
        let Some(token) = bearer(&mut parts.headers) else {
            return self.unauthorized(false);
        };
        let now = Instant::now();
        let app = {
            let mut auth = self.auth();
            let Some(app) = auth.admits(&token, now) else {
                return self.unauthorized(true);
            };
            let key = format!("mcp {}", digest(&token));
            if let Err(wait) = auth.limits.take(&key, MCP_PER_MINUTE, now) {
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
        r.headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        r
    }

    fn register(&self, body: &[u8]) -> Response<Body> {
        if let Some(r) = self.refused("register") {
            return r;
        }
        let Ok(asked) = serde_json::from_slice::<Value>(body) else {
            return oauth_error(
                StatusCode::BAD_REQUEST,
                "invalid_client_metadata",
                "the registration is not JSON",
            );
        };
        let redirects: Vec<String> =
            serde_json::from_value(asked["redirect_uris"].clone()).unwrap_or_default();
        if redirects.is_empty() || !redirects.iter().all(|r| self.redirects.contains(r)) {
            return oauth_error(
                StatusCode::BAD_REQUEST,
                "invalid_redirect_uri",
                "brain sends a sign-in back only to an app the person allowed with brain remote on",
            );
        }
        let method = &asked["token_endpoint_auth_method"];
        if !method.is_null() && method != "none" {
            return oauth_error(
                StatusCode::BAD_REQUEST,
                "invalid_client_metadata",
                "brain registers public clients only (token_endpoint_auth_method none)",
            );
        }
        let name: String = asked["client_name"]
            .as_str()
            .unwrap_or("an app")
            .chars()
            .filter(|c| !c.is_control())
            .take(60)
            .collect();
        let registered = (self.auth()).register(name.clone(), redirects.clone(), Instant::now());
        let Some(id) = registered else {
            return oauth_error(
                StatusCode::BAD_REQUEST,
                "invalid_client_metadata",
                "too many apps registered; restart brain remote to clear them",
            );
        };
        json_reply(
            StatusCode::CREATED,
            &json!({
                "client_id": id,
                "client_name": name,
                "redirect_uris": redirects,
                "grant_types": ["authorization_code", "refresh_token"],
                "response_types": ["code"],
                "token_endpoint_auth_method": "none",
            }),
        )
    }

    /// The parts of an authorization request every step checks; an error here is shown on the
    /// page, never sent to a redirect that is not the app's own.
    fn asked(&self, q: &HashMap<String, String>) -> Result<Asked, String> {
        let get = |k: &str| q.get(k).map(String::as_str).unwrap_or_default();
        let (client, redirect) = (get("client_id"), get("redirect_uri"));
        let auth = self.auth();
        let Some(c) = auth.clients.get(client) else {
            return Err(
                "This app is not registered with brain. Remove the connector and add it again."
                    .into(),
            );
        };
        if !c.redirects.iter().any(|r| r == redirect) {
            return Err("This sign-in names an address that is not the app's own.".into());
        }
        if get("response_type") != "code" {
            return Err("brain answers only the authorization code flow.".into());
        }
        if get("code_challenge_method") != "S256" || get("code_challenge").len() != 43 {
            return Err("brain needs PKCE with S256.".into());
        }
        let resource = get("resource");
        if !resource.is_empty() && canonical(resource) != canonical(&self.resource) {
            return Err("This sign-in is for another address.".into());
        }
        Ok(Asked {
            client: client.to_string(),
            redirect: redirect.to_string(),
            state: q.get("state").cloned(),
            challenge: get("code_challenge").to_string(),
            resource: (!resource.is_empty()).then(|| canonical(resource)),
        })
    }

    fn pairing_page(
        &self,
        q: &HashMap<String, String>,
        asked: &Asked,
        wrong: Option<&str>,
    ) -> Response<Body> {
        let name = self.auth().clients[&asked.client].name.clone();
        let to = origin_of(&asked.redirect).unwrap_or_default();
        let mut hidden = String::new();
        for k in [
            "client_id",
            "redirect_uri",
            "response_type",
            "code_challenge",
            "code_challenge_method",
            "state",
            "resource",
            "scope",
        ] {
            if let Some(v) = q.get(k) {
                hidden.push_str(&format!(
                    "<input type=\"hidden\" name=\"{k}\" value=\"{}\">",
                    escape_html(v)
                ));
            }
        }
        let wrong = wrong
            .map(|w| format!("<p><strong>{}</strong></p>", escape_html(w)))
            .unwrap_or_default();
        page(
            StatusCode::OK,
            &format!(
                "<h1>Let {} reach your brain?</h1><p>It signs in for {}. It may {}. Your notes stay on your computer; what it searches for and the notes it is shown go to that app.</p>{wrong}<form method=\"post\" action=\"/authorize\">{hidden}<p><label>Pairing code from <code>brain remote on</code><br><input name=\"pairing_code\" autocomplete=\"off\" autofocus required size=\"12\"></label></p><p><button name=\"answer\" value=\"allow\">Allow</button> <button name=\"answer\" value=\"deny\" formnovalidate>Deny</button></p></form>",
                escape_html(&name),
                escape_html(&to),
                if self.writes {
                    "search your notes, list what is due, save new notes and correct them"
                } else {
                    "search your notes and list what is due. It cannot change anything"
                },
            ),
            &self.redirects,
        )
    }

    /// The redirect back to the app, with `pairs`, its state and this server as the issuer.
    fn back_to(&self, asked: &Asked, pairs: &[(&str, &str)]) -> Response<Body> {
        let mut query = form_urlencoded::Serializer::new(String::new());
        for (k, v) in pairs {
            query.append_pair(k, v);
        }
        if let Some(state) = &asked.state {
            query.append_pair("state", state);
        }
        query.append_pair("iss", &self.base);
        let mut r = reply(StatusCode::SEE_OTHER, "text/plain", "");
        r.headers_mut().insert(
            header::LOCATION,
            HeaderValue::from_str(&format!("{}?{}", asked.redirect, query.finish()))
                .expect("an encoded address"),
        );
        r
    }

    fn authorize(&self, f: &HashMap<String, String>) -> Response<Body> {
        if let Some(r) = self.refused("authorize") {
            return r;
        }
        let asked = match self.asked(f) {
            Ok(asked) => asked,
            Err(said) => return refused_page(&said),
        };
        if f.get("answer").map(String::as_str) != Some("allow") {
            return self.back_to(&asked, &[("error", "access_denied")]);
        }
        let typed = f
            .get("pairing_code")
            .map(String::as_str)
            .unwrap_or_default();
        let now = Instant::now();
        if !self.auth().pair(typed, now) {
            return self.pairing_page(
                f,
                &asked,
                Some("That is not the pairing code brain remote on shows. Look again on your computer."),
            );
        }
        let code = self.auth().issue(&asked, now);
        self.back_to(&asked, &[("code", &code)])
    }

    fn token(&self, f: &HashMap<String, String>) -> Response<Body> {
        let get = |k: &str| f.get(k).map(String::as_str).unwrap_or_default();
        // A live refresh token is counted by its sign-in alone, so nothing sent by those who hold
        // none can use up a signed-in app's.
        let family = (get("grant_type") == "refresh_token")
            .then(|| self.auth().family(get("refresh_token")))
            .flatten();
        let step = family.map_or("token".to_string(), |f| format!("token {f}"));
        if let Some(r) = self.refused(&step) {
            return r;
        }
        let resource = get("resource");
        if !resource.is_empty() && canonical(resource) != canonical(&self.resource) {
            return oauth_error(
                StatusCode::BAD_REQUEST,
                "invalid_target",
                "brain serves only its own address",
            );
        }
        let now = Instant::now();
        let given = match get("grant_type") {
            "authorization_code" => self.auth().redeem(
                &Redeem {
                    code: get("code"),
                    client: get("client_id"),
                    redirect: get("redirect_uri"),
                    verifier: get("code_verifier"),
                    resource: (!resource.is_empty()).then(|| canonical(resource)),
                },
                now,
            ),
            "refresh_token" => (self.auth()).rotate(get("refresh_token"), get("client_id"), now),
            _ => {
                return oauth_error(
                    StatusCode::BAD_REQUEST,
                    "unsupported_grant_type",
                    "brain takes authorization_code and refresh_token",
                );
            }
        };
        match given {
            Some(tokens) => json_reply(StatusCode::OK, &tokens),
            None => oauth_error(
                StatusCode::BAD_REQUEST,
                "invalid_grant",
                "the code or refresh token is unknown, used, expired or not this app's; sign in again",
            ),
        }
    }
}

/// Answers connections until a stop is asked for, or the Funnel that carries them ends.
async fn serve(
    listener: tokio::net::TcpListener,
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

    /// Registering cannot fill memory, nor lock out the person's own app: a waiting one makes
    /// room, and one that signed in does not.
    #[test]
    fn a_33rd_app_takes_the_place_of_the_oldest_that_never_signed_in() {
        let start = Instant::now();
        let mut auth = Auth::new(start);
        let register = |auth: &mut Auth, n: u64| {
            let redirects = vec![CLAUDE_CALLBACK.to_string()];
            auth.register("app".into(), redirects, start + Duration::from_millis(n))
        };
        let ids: Vec<String> = (0..CLIENTS as u64)
            .map(|n| register(&mut auth, n).unwrap())
            .collect();
        let sign_in = |auth: &mut Auth, id: &str| {
            let code = signed_in(auth, id, start);
            auth.redeem(&redeem(&code, id), start)
        };
        assert!(sign_in(&mut auth, &ids[0]).is_some());
        let waiting = signed_in(&mut auth, &ids[1], start);
        let next = register(&mut auth, 100).unwrap();
        assert_eq!(auth.clients.len(), CLIENTS);
        assert!(auth.clients.contains_key(&ids[0]), "one that signed in");
        assert!(!auth.clients.contains_key(&ids[1]), "the oldest waiting");
        assert!(auth.clients.contains_key(&ids[2]) && auth.clients.contains_key(&next));
        // The code it was given goes with it.
        assert!(auth.redeem(&redeem(&waiting, &ids[1]), start).is_none());
        for id in ids[2..].iter().chain([&next]) {
            assert!(sign_in(&mut auth, id).is_some());
        }
        assert!(register(&mut auth, 101).is_none(), "all have a token");
    }

    #[test]
    fn the_mac_apps_own_tailscale_comes_before_the_path() {
        let dir = tempfile::tempdir().unwrap();
        let put = |name: &str| {
            write_atomic(dir.path(), Path::new(name), b"", Privacy::Private).unwrap();
            dir.path().join(name)
        };
        let on_path = put("tailscale");
        let app = dir.path().join("Tailscale-app");
        let found = || Tailscale::installed(&app, dir.path().as_os_str()).map(|t| t.0);
        assert_eq!(found(), Some(on_path));
        put("Tailscale-app");
        assert_eq!(found(), Some(app.clone()));
    }

    #[test]
    fn a_served_port_is_found_wherever_it_is_named_and_no_longer_one_is_not() {
        let served = json!({"Foreground": {"s": {"Web": {"desk.ts.net:443": {"Handlers": {"/": {"Proxy": "http://127.0.0.1:4100/"}}}}}}});
        assert!(names_port(&served, 4100));
        assert!(!names_port(&served, 410));
        assert!(!names_port(&json!({}), 4100));
    }

    #[test]
    fn a_resource_compares_as_rfc_8707_canonical() {
        assert_eq!(
            canonical("HTTPS://Brain.Example:443/mcp/"),
            "https://brain.example/mcp"
        );
        assert_ne!(
            canonical("https://brain.example/other"),
            canonical("https://brain.example/mcp")
        );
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
    fn a_pairing_code_is_read_as_a_person_types_it() {
        let code = new_pairing_code();
        assert_eq!(code.len(), 8);
        assert!(code.bytes().all(|b| CODE_LETTERS.contains(&b)));
        let typed = format!(" {} ", show_code(&code).to_lowercase());
        assert_eq!(typed_code(&typed), code);
    }

    #[test]
    fn a_window_refuses_past_its_count_and_says_how_long_to_wait() {
        let mut limits = Limits::default();
        let now = Instant::now();
        for _ in 0..3 {
            assert!(limits.take("k", 3, now).is_ok());
        }
        let wait = limits
            .take("k", 3, now + Duration::from_secs(20))
            .unwrap_err();
        assert_eq!(wait, Duration::from_secs(40));
        assert!(limits.take("other", 3, now).is_ok());
        assert!(limits.take("k", 3, now + MINUTE).is_ok());
    }

    #[test]
    fn html_is_escaped_on_the_pairing_page() {
        assert_eq!(
            escape_html("<b a=\"x\">'&\u{7}"),
            "&lt;b a=&quot;x&quot;&gt;&#39;&amp;"
        );
    }

    #[test]
    fn a_name_given_twice_in_a_form_is_kept_empty() {
        let f = form(b"code=a&code=b&state=s");
        assert_eq!(f["code"], "");
        assert_eq!(f["state"], "s");
    }

    #[test]
    fn a_redirect_to_allow_is_an_https_address_with_nothing_that_ends_a_header() {
        assert!(redirect_allowed("https://app.example:8443/oauth/callback"));
        let refused = [
            "http://app.example/cb",
            "https:///cb",
            "https://:443/cb",
            "https://*.example/cb",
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
        ];
        let taken: Vec<_> = refused.iter().filter(|r| redirect_allowed(r)).collect();
        assert!(taken.is_empty(), "{taken:?}");
    }

    #[test]
    fn a_pairing_code_works_once_and_not_past_ten_minutes_or_five_wrong_tries() {
        let start = Instant::now();
        let mut auth = Auth::new(start);
        let first = auth.pairing.code.clone();
        for _ in 0..WRONG_CODES - 1 {
            assert!(!auth.pair("AAAA-AAAA", start));
        }
        assert_eq!(auth.pairing.code, first);
        assert!(!auth.pair("AAAA-AAAA", start));
        assert_ne!(auth.pairing.code, first, "five wrong tries replace it");
        let now = auth.pairing.code.clone();
        assert!(auth.pair(&now, start));
        assert!(!auth.pair(&now, start), "a code pairs once");
        let late = auth.pairing.code.clone();
        assert!(!auth.pair(&late, start + PAIRING_LIFE));
        assert_ne!(auth.pairing.code, late, "a code past its life is replaced");
        let fresh = auth.pairing.code.clone();
        assert!(auth.pair(&fresh, start + PAIRING_LIFE));
    }

    /// RFC 7636, appendix B.
    #[test]
    fn pkce_takes_the_rfc_example_and_refuses_a_plain_challenge() {
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let challenge = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        assert!(pkce_matches(verifier, challenge));
        assert!(!pkce_matches(verifier, verifier));
        assert!(!pkce_matches("short", challenge));
    }

    const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";

    fn app() -> Signed {
        Signed {
            client: "c".into(),
            origin: "https://claude.ai".into(),
        }
    }

    fn signed_in(auth: &mut Auth, client: &str, now: Instant) -> String {
        auth.clients.entry(client.into()).or_insert(Client {
            name: "app".into(),
            redirects: vec![CLAUDE_CALLBACK.into()],
            registered: now,
            signed_in: false,
        });
        let asked = Asked {
            client: client.into(),
            redirect: CLAUDE_CALLBACK.into(),
            state: None,
            challenge: "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM".into(),
            resource: Some("https://brain.example/mcp".into()),
        };
        auth.issue(&asked, now)
    }

    fn redeem<'a>(code: &'a str, client: &'a str) -> Redeem<'a> {
        Redeem {
            code,
            client,
            redirect: CLAUDE_CALLBACK,
            verifier: VERIFIER,
            resource: Some("https://brain.example/mcp".into()),
        }
    }

    #[test]
    fn a_code_is_used_once_by_its_own_sign_in_within_a_minute() {
        let now = Instant::now();
        let mut auth = Auth::new(now);
        let code = signed_in(&mut auth, "c", now);
        assert!(auth.redeem(&redeem(&code, "c"), now).is_some());
        assert!(auth.redeem(&redeem(&code, "c"), now).is_none(), "used once");
        let late = signed_in(&mut auth, "c", now);
        assert!(auth.redeem(&redeem(&late, "c"), now + CODE_LIFE).is_none());
        let wrongs: [fn(&mut Redeem<'_>); 5] = [
            |r| r.client = "another",
            |r| r.redirect = "https://claude.ai/api/mcp/auth_callback/",
            |r| r.resource = None,
            |r| r.resource = Some("https://elsewhere.example/mcp".into()),
            |r| r.verifier = "another-verifier-of-forty-three-characters-x",
        ];
        for wrong in wrongs {
            let code = signed_in(&mut auth, "c", now);
            let mut r = redeem(&code, "c");
            wrong(&mut r);
            assert!(auth.redeem(&r, now).is_none());
            // A wrong try uses the code up.
            assert!(auth.redeem(&redeem(&code, "c"), now).is_none());
        }
    }

    #[test]
    fn a_refresh_token_is_its_apps_once_and_a_second_use_ends_its_family() {
        let now = Instant::now();
        let mut auth = Auth::new(now);
        let code = signed_in(&mut auth, "c", now);
        let first = auth.redeem(&redeem(&code, "c"), now).unwrap();
        assert_eq!(first["expires_in"], 3600);
        let old = first["refresh_token"].as_str().unwrap();
        assert!(
            auth.rotate(old, "another", now).is_none(),
            "not another app's"
        );
        let next = auth.rotate(old, "c", now).unwrap();
        let second = signed_in(&mut auth, "c", now);
        let other = auth.redeem(&redeem(&second, "c"), now);
        assert_eq!(auth.access.len(), 3);
        // The old one again: the family that holds it is ended, and no other.
        assert!(auth.rotate(old, "c", now).is_none());
        let newest = next["refresh_token"].as_str().unwrap();
        assert!(auth.rotate(newest, "c", now).is_none());
        assert_eq!(auth.access.len(), 1);
        let kept = other.unwrap();
        assert!(
            auth.rotate(kept["refresh_token"].as_str().unwrap(), "c", now)
                .is_some()
        );
    }

    #[test]
    fn tokens_are_kept_as_digests_and_the_newest_refresh_tokens_alone() {
        let start = Instant::now();
        let mut auth = Auth::new(start);
        let first = auth.tokens(app(), "f", start);
        let (access, refresh) = (&first["access_token"], &first["refresh_token"]);
        assert!(!auth.access.contains_key(access.as_str().unwrap()));
        assert!(!auth.refresh.contains_key(refresh.as_str().unwrap()));
        for n in 1..=GRANTS as u64 {
            auth.tokens(app(), "f", start + Duration::from_millis(n));
        }
        assert_eq!(auth.refresh.len(), GRANTS);
        assert!(
            !auth
                .refresh
                .contains_key(&digest(refresh.as_str().unwrap()))
        );
    }

    #[test]
    fn an_access_token_lets_its_app_in_for_an_hour() {
        let now = Instant::now();
        let mut auth = Auth::new(now);
        let tokens = auth.tokens(app(), "f", now);
        let access = tokens["access_token"].as_str().unwrap();
        assert_eq!(auth.admits(access, now), Some(app()));
        assert_eq!(auth.admits(access, now + ACCESS_LIFE), None);
        assert_eq!(auth.admits("not-a-token", now), None);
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
    }
}
