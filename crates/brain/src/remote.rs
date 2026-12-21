//! `brain remote`: reaching this person's brain from a web chat app that takes remote MCP
//! connectors (claude.ai first), while the notes stay on this computer.
//!
//! `brain remote on` serves the MCP server over Streamable HTTP on `127.0.0.1` only, for as long
//! as it runs. A tunnel the person owns carries it to a public HTTPS address: Tailscale Funnel,
//! which `--tailscale` turns on and off, or any other they name with `--url`. Every request but
//! the sign-in needs a bearer token, and a token is only given out by the OAuth 2.1 sign-in
//! below, which asks for the pairing code this command prints on the person's own screen. So the
//! address alone opens nothing, and no secret is ever part of it.
//!
//! The sign-in is the smallest authorization server the connector specs ask for: protected
//! resource metadata (RFC 9728), authorization server metadata (RFC 8414), dynamic client
//! registration (RFC 7591) for redirect addresses the person allows, the authorization code grant
//! with PKCE S256 only, the resource indicator (RFC 8707) and rotating refresh tokens. Tokens are
//! held in this process alone, as SHA-256 digests: stopping it ends every one, and nothing about
//! them is written to disk.
//!
//! Only the reading tools are served unless `--writes` turns saving on (`mcp::Remote`).

use std::collections::HashMap;
use std::convert::Infallible;
use std::io::Write as _;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::Context;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use brain_platform::clock::Clock;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Lock, Privacy, write_atomic};
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::header::{self, HeaderValue};
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::config::Config;
use crate::mcp;

/// The port on `127.0.0.1` a tunnel forwards to, unless `--port` names another.
pub const PORT: u16 = 8787;
/// Where claude.ai, Claude Desktop, Cowork and the mobile apps finish a connector's sign-in.
pub const CLAUDE_CALLBACK: &str = "https://claude.ai/api/mcp/auth_callback";
/// The one scope: what the connection may do is set by `--writes`, for every app alike.
const SCOPE: &str = "brain";
/// Held while a remote connection is served, and freed by the system however the process ends.
const LOCK: &str = "remote.lock";
/// Left by `brain remote off` for the serving process to find.
const STOP: &str = "remote.stop";
/// Written while Funnel serves for brain, so `off` turns it off even after a crash.
const FUNNEL: &str = "remote.funnel";

const ACCESS_LIFE: Duration = Duration::from_secs(60 * 60);
const CODE_LIFE: Duration = Duration::from_secs(60);
/// Wrong pairing codes before the code is replaced with a new one on the person's screen.
const WRONG_CODES: u8 = 5;
/// The most apps registered at once; more is refused, so registering cannot fill memory.
const CLIENTS: usize = 32;
/// Refresh tokens kept at once, the oldest dropped past it.
const GRANTS: usize = 64;
const MCP_BODY: usize = 256 * 1024;
const FORM_BODY: usize = 16 * 1024;
/// Connections open at once; one more is closed unanswered.
const CONNECTIONS: usize = 32;
/// Calls a minute: per token on `/mcp`, and in all for each sign-in step.
const MCP_PER_MINUTE: u32 = 120;
const SIGN_IN_PER_MINUTE: u32 = 20;
const MINUTE: Duration = Duration::from_secs(60);

/// What `brain remote on` was asked for.
pub struct On {
    /// The public HTTPS address the person's own tunnel serves, origin only.
    pub url: Option<String>,
    /// Turn Tailscale Funnel on for the time this runs, and take the address from it.
    pub tailscale: bool,
    pub port: u16,
    /// Serve `capture` and `correct` too.
    pub writes: bool,
    /// Redirect addresses an app may register beside claude.ai's.
    pub redirects: Vec<String>,
}

/// Serves until `brain remote off`, Ctrl-C or the end of the process.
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
            is_https_address(r),
            "{r} is not an https address an app can be sent back to"
        );
        redirects.push(r.clone());
    }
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
    let mut origins: Vec<String> = redirects.iter().filter_map(|r| origin_of(r)).collect();
    origins.push(base.clone());
    origins.sort();
    origins.dedup();
    let mcp = mcp::Remote::new(
        dirs,
        clock,
        on.writes,
        vec![host.clone(), "127.0.0.1".into(), "localhost".into()],
        origins.clone(),
    )?;
    let app = Arc::new(App {
        resource: format!("{base}/mcp"),
        base,
        redirects,
        origins,
        writes: on.writes,
        auth: Mutex::new(Auth::new()),
        mcp,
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
    let port = listener.local_addr()?.port();
    if let Some(ts) = &funnel {
        // Written first, so a Funnel left on by a crash after it starts is still turned off.
        write_atomic(&dirs.data, Path::new(FUNNEL), b"on\n", Privacy::Private)?;
        if let Err(e) = ts.start(port) {
            brain_platform::fs::remove(&dirs.data.join(FUNNEL))?;
            return Err(e);
        }
    }
    let code = app.auth().pairing.code.clone();
    println!(
        "brain is reachable at {}\nIt serves {} for as long as this runs.",
        app.resource,
        if app.writes {
            "search, due, capture and correct"
        } else {
            "search and due, reading only"
        }
    );
    println!("Add {} as a custom connector in claude.ai.", app.resource);
    println!("Pairing code to type when it asks: {}", show_code(&code));
    println!("Stop with Ctrl-C or brain remote off.");
    let _ = std::io::stdout().flush();
    let served = runtime.block_on(serve(listener, app.clone(), &dirs.data));
    app.mcp.finish();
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
        "brain is no longer reachable remotely, and every app signed in to it is signed out."
            .to_string()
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

/// `https://host` with nothing after it: the address an app is given, port 443 alone.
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

fn is_https_address(url: &str) -> bool {
    url.strip_prefix("https://")
        .and_then(|rest| rest.split('/').next())
        .is_some_and(|host| !host.is_empty() && !host.contains('@'))
        && !url.contains('#')
}

fn origin_of(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://")?;
    let host = rest.split('/').next()?;
    Some(format!("https://{}", host.to_ascii_lowercase()))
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

/// What a token is kept as, so a copy of memory holds no token that works.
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

struct Client {
    name: String,
    redirects: Vec<String>,
}

struct Pairing {
    code: String,
    wrong: u8,
}

struct Code {
    client: String,
    redirect: String,
    challenge: String,
    until: Instant,
}

struct Access {
    until: Instant,
}

struct Grant {
    client: String,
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

/// Every sign-in and token this process gave out.
struct Auth {
    clients: HashMap<String, Client>,
    pairing: Pairing,
    codes: HashMap<String, Code>,
    access: HashMap<String, Access>,
    refresh: HashMap<String, Grant>,
    limits: Limits,
}

impl Auth {
    fn new() -> Auth {
        Auth {
            clients: HashMap::new(),
            pairing: Pairing {
                code: new_pairing_code(),
                wrong: 0,
            },
            codes: HashMap::new(),
            access: HashMap::new(),
            refresh: HashMap::new(),
            limits: Limits::default(),
        }
    }

    /// A fresh pairing code, said on the person's screen, never anywhere else.
    fn next_code(&mut self) {
        self.pairing = Pairing {
            code: new_pairing_code(),
            wrong: 0,
        };
        println!(
            "Pairing code for the next app: {}",
            show_code(&self.pairing.code)
        );
        let _ = std::io::stdout().flush();
    }

    /// Checks a typed pairing code; the right one is used up, and too many wrong ones replace it.
    fn pair(&mut self, typed: &str) -> bool {
        if same(&typed_code(typed), &self.pairing.code) {
            self.next_code();
            return true;
        }
        self.pairing.wrong += 1;
        if self.pairing.wrong >= WRONG_CODES {
            println!("Too many wrong pairing codes; that one no longer works.");
            self.next_code();
        }
        false
    }

    fn tokens(&mut self, client: &str, now: Instant) -> Value {
        let access = new_token();
        let refresh = new_token();
        self.access.retain(|_, a| a.until > now);
        self.access.insert(
            digest(&access),
            Access {
                until: now + ACCESS_LIFE,
            },
        );
        if self.refresh.len() >= GRANTS
            && let Some(oldest) = self
                .refresh
                .iter()
                .min_by_key(|(_, g)| g.made)
                .map(|(k, _)| k.clone())
        {
            self.refresh.remove(&oldest);
        }
        self.refresh.insert(
            digest(&refresh),
            Grant {
                client: client.to_string(),
                made: now,
            },
        );
        json!({
            "access_token": access,
            "token_type": "Bearer",
            "expires_in": ACCESS_LIFE.as_secs(),
            "refresh_token": refresh,
            "scope": SCOPE,
        })
    }

    fn admits(&self, token: &str, now: Instant) -> bool {
        self.access
            .get(&digest(token))
            .is_some_and(|a| a.until > now)
    }
}

struct App {
    base: String,
    resource: String,
    redirects: Vec<String>,
    origins: Vec<String>,
    writes: bool,
    auth: Mutex<Auth>,
    mcp: mcp::Remote,
}

type Body = BoxBody<Bytes, Infallible>;

fn full(bytes: impl Into<Bytes>) -> Body {
    Full::new(bytes.into()).boxed()
}

fn reply(status: StatusCode, content_type: &str, body: impl Into<Bytes>) -> Response<Body> {
    let mut r = Response::new(full(body));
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
    s.chars()
        .flat_map(|c| match c {
            '&' => "&amp;".chars().collect::<Vec<_>>(),
            '<' => "&lt;".chars().collect(),
            '>' => "&gt;".chars().collect(),
            '"' => "&quot;".chars().collect(),
            '\'' => "&#39;".chars().collect(),
            c if c.is_control() => Vec::new(),
            c => vec![c],
        })
        .collect()
}

/// The page asks for the pairing code; it can be framed by no other page.
fn page(status: StatusCode, inner: &str) -> Response<Body> {
    let mut r = reply(
        status,
        "text/html; charset=utf-8",
        format!(
            "<!doctype html><html><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\"><title>brain</title></head><body style=\"font-family:system-ui;max-width:32em;margin:3em auto;padding:0 1em\">{inner}</body></html>"
        ),
    );
    let h = r.headers_mut();
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'",
        ),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    r
}

/// What an authorization request carries, checked against the registered app.
struct Asked {
    client: String,
    redirect: String,
    state: Option<String>,
    challenge: String,
}

impl App {
    fn auth(&self) -> MutexGuard<'_, Auth> {
        self.auth.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn metadata_resource(&self) -> Value {
        json!({
            "resource": self.resource,
            "authorization_servers": [self.base],
            "scopes_supported": [SCOPE],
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
            "scopes_supported": [SCOPE],
            "response_types_supported": ["code"],
            "response_modes_supported": ["query"],
            "grant_types_supported": ["authorization_code", "refresh_token"],
            "token_endpoint_auth_methods_supported": ["none"],
            "code_challenge_methods_supported": ["S256"],
            "authorization_response_iss_parameter_supported": true,
        })
    }

    fn unauthorized(&self, presented: bool) -> Response<Body> {
        let mut r = json_reply(
            StatusCode::UNAUTHORIZED,
            &json!({"error": "invalid_token", "error_description": "sign in to brain first"}),
        );
        let error = if presented {
            ", error=\"invalid_token\""
        } else {
            ""
        };
        r.headers_mut().insert(
            header::WWW_AUTHENTICATE,
            HeaderValue::from_str(&format!(
                "Bearer resource_metadata=\"{}/.well-known/oauth-protected-resource/mcp\", scope=\"{SCOPE}\"{error}",
                self.base
            ))
            .expect("an ascii header"),
        );
        r
    }

    /// A browser's Origin, when one is sent, is the sign-in page's own or an allowed app's.
    fn origin_allowed(&self, req: &Request<Incoming>) -> bool {
        match req.headers().get(header::ORIGIN) {
            None => true,
            Some(o) => o
                .to_str()
                .is_ok_and(|o| self.origins.iter().any(|a| a.eq_ignore_ascii_case(o))),
        }
    }

    async fn route(self: Arc<Self>, req: Request<Incoming>) -> Response<Body> {
        if !self.origin_allowed(&req) {
            return reply(StatusCode::FORBIDDEN, "text/plain", "origin not allowed");
        }
        let path = req.uri().path().to_string();
        match (req.method().clone(), path.as_str()) {
            (Method::GET, "/.well-known/oauth-protected-resource")
            | (Method::GET, "/.well-known/oauth-protected-resource/mcp") => {
                json_reply(StatusCode::OK, &self.metadata_resource())
            }
            (Method::GET, "/.well-known/oauth-authorization-server")
            | (Method::GET, "/.well-known/openid-configuration") => {
                json_reply(StatusCode::OK, &self.metadata_server())
            }
            (Method::POST, "/register") => match read(req, FORM_BODY).await {
                Some(body) => self.register(&body),
                None => too_large(),
            },
            (Method::GET, "/authorize") => {
                let query = form(req.uri().query().unwrap_or_default().as_bytes());
                self.authorize_page(&query)
            }
            (Method::POST, "/authorize") => match read(req, FORM_BODY).await {
                Some(body) => self.authorize(&form(&body)),
                None => too_large(),
            },
            (Method::POST, "/token") => match read(req, FORM_BODY).await {
                Some(body) => self.token(&form(&body)),
                None => too_large(),
            },
            (_, "/mcp") => self.mcp(req).await,
            _ => reply(StatusCode::NOT_FOUND, "text/plain", "not found"),
        }
    }

    async fn mcp(&self, req: Request<Incoming>) -> Response<Body> {
        let token = req
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| {
                v.strip_prefix("Bearer ")
                    .or_else(|| v.strip_prefix("bearer "))
            })
            .map(str::trim)
            .map(str::to_string);
        let Some(token) = token else {
            return self.unauthorized(false);
        };
        let now = Instant::now();
        {
            let mut auth = self.auth();
            if !auth.admits(&token, now) {
                return self.unauthorized(true);
            }
            if let Err(wait) =
                auth.limits
                    .take(&format!("mcp {}", digest(&token)), MCP_PER_MINUTE, now)
            {
                return too_many(wait);
            }
        }
        let (parts, body) = req.into_parts();
        let bytes = match Limited::new(body, MCP_BODY).collect().await {
            Ok(b) => b.to_bytes(),
            Err(_) => return too_large(),
        };
        let mut forwarded = Request::from_parts(parts, Full::new(bytes));
        // The token is brain's own and goes no further.
        forwarded.headers_mut().remove(header::AUTHORIZATION);
        self.mcp.handle(forwarded).await
    }

    /// The refusal when a sign-in step has been asked too often this minute.
    fn refused(&self, step: &str) -> Option<Response<Body>> {
        self.auth()
            .limits
            .take(step, SIGN_IN_PER_MINUTE, Instant::now())
            .err()
            .map(too_many)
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
        let redirects: Vec<String> = asked["redirect_uris"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if redirects.is_empty() || !redirects.iter().all(|r| self.redirects.contains(r)) {
            return oauth_error(
                StatusCode::BAD_REQUEST,
                "invalid_redirect_uri",
                "brain sends a sign-in back only to an app the person allowed with brain remote on",
            );
        }
        let method = asked["token_endpoint_auth_method"]
            .as_str()
            .unwrap_or("none");
        if method != "none" {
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
        let mut auth = self.auth();
        if auth.clients.len() >= CLIENTS {
            return oauth_error(
                StatusCode::BAD_REQUEST,
                "invalid_client_metadata",
                "too many apps registered; restart brain remote to clear them",
            );
        }
        let id = new_token();
        auth.clients.insert(
            id.clone(),
            Client {
                name: name.clone(),
                redirects: redirects.clone(),
            },
        );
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
        let client = get("client_id");
        let redirect = get("redirect_uri");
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
        })
    }

    fn authorize_page(&self, q: &HashMap<String, String>) -> Response<Body> {
        match self.asked(q) {
            Ok(asked) => self.pairing_page(q, &asked, None),
            Err(said) => page(
                StatusCode::BAD_REQUEST,
                &format!("<p>{}</p>", escape_html(&said)),
            ),
        }
    }

    fn pairing_page(
        &self,
        q: &HashMap<String, String>,
        asked: &Asked,
        wrong: Option<&str>,
    ) -> Response<Body> {
        let name = self
            .auth()
            .clients
            .get(&asked.client)
            .map(|c| c.name.clone())
            .unwrap_or_default();
        let to = origin_of(&asked.redirect).unwrap_or_default();
        let may = if self.writes {
            "search your notes, list what is due, save new notes and correct them"
        } else {
            "search your notes and list what is due. It cannot change anything"
        };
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
                may
            ),
        )
    }

    fn back_to(&self, asked: &Asked, pairs: &[(&str, &str)]) -> Response<Body> {
        let mut query = form_urlencoded::Serializer::new(String::new());
        for (k, v) in pairs {
            query.append_pair(k, v);
        }
        if let Some(state) = &asked.state {
            query.append_pair("state", state);
        }
        query.append_pair("iss", &self.base);
        let join = if asked.redirect.contains('?') {
            '&'
        } else {
            '?'
        };
        let mut r = reply(StatusCode::SEE_OTHER, "text/plain", "");
        r.headers_mut().insert(
            header::LOCATION,
            HeaderValue::from_str(&format!("{}{join}{}", asked.redirect, query.finish()))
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
            Err(said) => {
                return page(
                    StatusCode::BAD_REQUEST,
                    &format!("<p>{}</p>", escape_html(&said)),
                );
            }
        };
        if f.get("answer").map(String::as_str) != Some("allow") {
            return self.back_to(&asked, &[("error", "access_denied")]);
        }
        let typed = f
            .get("pairing_code")
            .map(String::as_str)
            .unwrap_or_default();
        if !self.auth().pair(typed) {
            return self.pairing_page(
                f,
                &asked,
                Some("That is not the pairing code brain remote on shows. Look again on your computer."),
            );
        }
        let code = new_token();
        let mut auth = self.auth();
        let now = Instant::now();
        auth.codes.retain(|_, c| c.until > now);
        auth.codes.insert(
            digest(&code),
            Code {
                client: asked.client.clone(),
                redirect: asked.redirect.clone(),
                challenge: asked.challenge.clone(),
                until: now + CODE_LIFE,
            },
        );
        drop(auth);
        self.back_to(&asked, &[("code", &code)])
    }

    fn token(&self, f: &HashMap<String, String>) -> Response<Body> {
        if let Some(r) = self.refused("token") {
            return r;
        }
        let get = |k: &str| f.get(k).map(String::as_str).unwrap_or_default();
        let resource = get("resource");
        if !resource.is_empty() && canonical(resource) != canonical(&self.resource) {
            return oauth_error(
                StatusCode::BAD_REQUEST,
                "invalid_target",
                "brain serves only its own address",
            );
        }
        let now = Instant::now();
        let mut auth = self.auth();
        let client = get("client_id");
        match get("grant_type") {
            "authorization_code" => {
                // A code is used once, whatever becomes of this request.
                let Some(code) = auth.codes.remove(&digest(get("code"))) else {
                    return oauth_error(
                        StatusCode::BAD_REQUEST,
                        "invalid_grant",
                        "the code is unknown, used or expired",
                    );
                };
                if code.until <= now
                    || code.client != client
                    || code.redirect != get("redirect_uri")
                    || !pkce_matches(get("code_verifier"), &code.challenge)
                {
                    return oauth_error(
                        StatusCode::BAD_REQUEST,
                        "invalid_grant",
                        "the code does not match this request",
                    );
                }
                json_reply(StatusCode::OK, &auth.tokens(client, now))
            }
            "refresh_token" => {
                let key = digest(get("refresh_token"));
                match auth.refresh.get(&key) {
                    Some(g) if g.client == client => {
                        auth.refresh.remove(&key);
                        json_reply(StatusCode::OK, &auth.tokens(client, now))
                    }
                    _ => oauth_error(
                        StatusCode::BAD_REQUEST,
                        "invalid_grant",
                        "the refresh token is unknown or used; sign in again",
                    ),
                }
            }
            _ => oauth_error(
                StatusCode::BAD_REQUEST,
                "unsupported_grant_type",
                "brain takes authorization_code and refresh_token",
            ),
        }
    }
}

/// A request's body, or `None` past `most` bytes.
async fn read(req: Request<Incoming>, most: usize) -> Option<Bytes> {
    Limited::new(req.into_body(), most)
        .collect()
        .await
        .ok()
        .map(|b| b.to_bytes())
}

fn too_large() -> Response<Body> {
    reply(
        StatusCode::PAYLOAD_TOO_LARGE,
        "text/plain",
        "request too large",
    )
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
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let (stream, _) = accepted?;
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
                        .header_read_timeout(Duration::from_secs(10))
                        .serve_connection(TokioIo::new(stream), service)
                        .await;
                    drop(permit);
                });
            }
            _ = tokio::signal::ctrl_c() => return Ok(()),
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

    /// RFC 7636, appendix B.
    #[test]
    fn pkce_takes_the_rfc_example_and_refuses_a_plain_challenge() {
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let challenge = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        assert!(pkce_matches(verifier, challenge));
        assert!(!pkce_matches(verifier, verifier));
        assert!(!pkce_matches("short", challenge));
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
    fn only_an_https_origin_on_port_443_is_an_address() {
        assert_eq!(
            origin_host("https://Mac.tail1.ts.net/").unwrap(),
            "mac.tail1.ts.net"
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

    #[test]
    fn a_pairing_code_is_read_as_a_person_types_it() {
        let code = new_pairing_code();
        assert_eq!(code.len(), 8);
        assert!(code.bytes().all(|b| CODE_LETTERS.contains(&b)));
        let typed = format!(" {} ", show_code(&code).to_lowercase());
        assert_eq!(typed_code(&typed), code);
    }

    #[test]
    fn a_wrong_code_too_often_replaces_it() {
        let mut auth = Auth::new();
        let first = auth.pairing.code.clone();
        for _ in 0..WRONG_CODES - 1 {
            assert!(!auth.pair("AAAA-AAAA"));
        }
        assert_eq!(auth.pairing.code, first);
        assert!(!auth.pair("AAAA-AAAA"));
        assert_ne!(auth.pairing.code, first);
        assert!(!auth.pair(&first), "a replaced code no longer pairs");
        let now = auth.pairing.code.clone();
        assert!(auth.pair(&now));
        assert!(!auth.pair(&now), "a code pairs once");
    }

    #[test]
    fn an_access_token_expires_and_is_kept_only_as_a_digest() {
        let mut auth = Auth::new();
        let now = Instant::now();
        let t = auth.tokens("c", now);
        let access = t["access_token"].as_str().unwrap();
        assert!(auth.admits(access, now));
        assert!(!auth.admits(access, now + ACCESS_LIFE));
        assert!(!auth.access.contains_key(access));
        assert!(
            !auth
                .refresh
                .contains_key(t["refresh_token"].as_str().unwrap())
        );
    }

    #[test]
    fn refresh_tokens_past_the_cap_drop_the_oldest() {
        let mut auth = Auth::new();
        let start = Instant::now();
        let first = auth.tokens("c", start)["refresh_token"]
            .as_str()
            .unwrap()
            .to_string();
        for n in 1..=GRANTS as u64 {
            auth.tokens("c", start + Duration::from_millis(n));
        }
        assert_eq!(auth.refresh.len(), GRANTS);
        assert!(!auth.refresh.contains_key(&digest(&first)));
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
}
