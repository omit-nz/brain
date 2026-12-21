//! `brain connect chatgpt`: ChatGPT reaches brain through OpenAI's Secure MCP Tunnel, whose
//! `tunnel-client` runs on the person's computer. On Windows this finds or installs
//! `tunnel-client`, asks for the tunnel id and the API key (the key without showing it), keeps
//! the key in a file only the person can read, and registers a scheduled task that runs
//! `brain chatgpt-tunnel` at each logon, which starts `tunnel-client` and starts it again when it
//! stops, a bounded number of times. Everything it writes is in one folder of brain's data folder,
//! and `--remove` deletes that folder and the task. On macOS and Linux it prints the steps to do
//! by hand and writes nothing.
//!
//! What it cannot do is in the person's browser: make the tunnel and the key, add the server in
//! ChatGPT and paste the custom instructions. No supported call says whether the person's ChatGPT
//! plan allows a custom MCP server (the key reaches only the tunnel's own metadata), so it asks.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::update;
use anyhow::Context;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{
    self as files, Lock, Privacy, create_dir_user_only, open_append_user_only, remove_any,
    write_atomic, write_user_only,
};
use brain_platform::process::{self, Group};
use brain_platform::task::{self, Scheduler};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// brain's folder for the tunnel, in its data folder.
pub const FOLDER: &str = "chatgpt";
pub const KEY: &str = "key";
pub const SETTINGS: &str = "settings.toml";
pub const STATE: &str = "state.json";
pub const LOG: &str = "tunnel.log";
pub const LOCK: &str = "tunnel.lock";
pub const SOCKET: &str = "health.sock";
pub const CLIENT: &str = "tunnel-client";

/// A log past this is moved aside, once, before the next start.
const LOG_LIMIT: u64 = 10 * 1024 * 1024;

/// The plans OpenAI's help page names as allowing a custom MCP server.
const PLANS: [&str; 3] = ["Business", "Enterprise", "Edu"];

/// The one sentence a plan off that list hears.
pub const NO_PLAN: &str = "ChatGPT lets only its Business, Enterprise and Edu plans add a custom MCP \
                       server, so it cannot reach brain on your plan; nothing was set up.";

/// The release of OpenAI's `tunnel-client` brain installs when none is on PATH, and the SHA-256 of
/// its Windows x64 archive, from that release's `SHA256SUMS.txt` (11 December 2026). An archive
/// that does not match is refused.
pub const CLIENT_PIN: Pin = Pin {
    url: "https://github.com/openai/tunnel-client/releases/download/v0.0.23/tunnel-client-v0.0.23-windows-amd64.zip",
    sha256: "9a6916c05318ec1eca4caeb2b1706e6f888560476633784aa93b887519bc5e36",
};

const CLIENT_PAGE: &str = "https://github.com/openai/tunnel-client/releases";

/// A download brain trusts by its hash alone.
pub struct Pin {
    pub url: &'static str,
    pub sha256: &'static str,
}

/// How the supervisor starts `tunnel-client` again: after `first`, doubling to at most `most`,
/// and not after `tries` starts in a row that each ended before `healthy`.
pub struct Backoff {
    pub first: Duration,
    pub most: Duration,
    pub tries: u32,
    pub healthy: Duration,
}

pub const BACKOFF: Backoff = Backoff {
    first: Duration::from_secs(5),
    most: Duration::from_secs(600),
    tries: 10,
    healthy: Duration::from_secs(600),
};

impl Backoff {
    /// The wait before start `n` (1 for the first start again).
    pub fn delay(&self, n: u32) -> Duration {
        self.first
            .saturating_mul(1 << (n.saturating_sub(1)).min(20))
            .min(self.most)
    }
}

/// What `brain connect chatgpt` wrote, read again by the supervisor at each logon.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Settings {
    pub tunnel_id: String,
    /// The full path of `tunnel-client`.
    pub client: PathBuf,
    /// The full path of the brain that serves ChatGPT, which the task runs too.
    pub brain: PathBuf,
    /// The scheduled task's name.
    pub task: String,
    /// The `BRAIN_HOME` the brain was set up under, given to the brain `tunnel-client` starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brain_home: Option<PathBuf>,
}

/// What the supervisor last did, for `brain status`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct State {
    /// `running`, `waiting` (to start it again) or `stopped` (after the bound).
    pub state: String,
    /// Starts in a row that ended early.
    pub tries: u32,
    /// How `tunnel-client` last ended.
    #[serde(default)]
    pub ended: Option<String>,
}

pub fn folder(dirs: &Dirs) -> PathBuf {
    dirs.data.join(FOLDER)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn digest_of(path: &Path) -> String {
    hex(&Sha256::digest(path.to_string_lossy().as_bytes()))
}

/// The task's name: one for the person's own brain, and one of its own for a brain run under
/// `BRAIN_HOME`, so a scratch brain never takes the person's task.
pub fn task_name(folder: &Path, own_home: bool) -> String {
    if own_home {
        format!("brain ChatGPT tunnel {}", &digest_of(folder)[..8])
    } else {
        "brain ChatGPT tunnel".to_string()
    }
}

/// The group the supervisor and everything it starts run in, named by the folder.
pub fn group_name(folder: &Path) -> String {
    format!("brain-chatgpt-tunnel-{}", &digest_of(folder)[..16])
}

/// The scheduler `BRAIN_SCHTASKS` names, which a test sets, or this computer's.
pub fn scheduler() -> Scheduler {
    Scheduler {
        program: std::env::var_os("BRAIN_SCHTASKS")
            .map_or_else(task::system_scheduler, PathBuf::from),
    }
}

pub fn read_settings(folder: &Path) -> anyhow::Result<Option<Settings>> {
    let path = folder.join(SETTINGS);
    match std::fs::read_to_string(&path) {
        Ok(text) => Ok(Some(
            toml::from_str(&text).with_context(|| format!("reading {}", path.display()))?,
        )),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

pub fn read_state(folder: &Path) -> Option<State> {
    serde_json::from_slice(&std::fs::read(folder.join(STATE)).ok()?).ok()
}

fn write_state(folder: &Path, state: &State) -> io::Result<()> {
    write_atomic(
        folder,
        Path::new(STATE),
        &serde_json::to_vec(state).map_err(io::Error::other)?,
        Privacy::Private,
    )
}

/// A tunnel id as platform.openai.com shows one.
fn is_tunnel_id(id: &str) -> bool {
    let rest = match id.strip_prefix("tunnel_") {
        Some(r) => r,
        None => return false,
    };
    let rest = match rest.split_once('_') {
        Some((scope, rest)) if scope.len() == 4 && lower_alnum(scope) => rest,
        Some(_) => return false,
        None => rest,
    };
    rest.len() == 32 && lower_alnum(rest)
}

fn lower_alnum(s: &str) -> bool {
    s.bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// An OpenAI API key, as pasted: a stray paste or a key cut short is not one.
fn is_key(key: &str) -> bool {
    key.strip_prefix("sk-").is_some_and(|rest| {
        rest.len() >= 20
            && rest
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    })
}

/// A plan as the person typed it, on the list or not.
pub fn plan_allows(answer: &str) -> bool {
    let a = answer.trim().to_lowercase();
    let a = a.strip_prefix("chatgpt ").unwrap_or(&a);
    let a = a.strip_suffix(" plan").unwrap_or(a);
    PLANS.iter().any(|p| p.eq_ignore_ascii_case(a.trim()))
}

/// How brain asks the person something.
pub trait Ask {
    fn line(&mut self, prompt: &str) -> io::Result<String>;
    /// A line that does not show as it is typed or pasted.
    fn hidden(&mut self, prompt: &str) -> io::Result<String>;
}

/// The terminal brain runs in.
pub struct Terminal;

impl Ask for Terminal {
    fn line(&mut self, prompt: &str) -> io::Result<String> {
        print!("{prompt}");
        io::stdout().flush()?;
        let mut line = String::new();
        io::stdin().read_line(&mut line)?;
        Ok(line)
    }

    fn hidden(&mut self, prompt: &str) -> io::Result<String> {
        print!("{prompt}");
        io::stdout().flush()?;
        process::read_hidden_line()
    }
}

const BROWSER_FIRST: &str = "\
Two steps happen in your browser first. Do them now, then come back here:
1. On https://platform.openai.com/settings, under your organization's settings, make a tunnel
   and link it to your ChatGPT workspace. Copy its id; it starts with tunnel_.
2. On https://platform.openai.com/api-keys, make an API key set to Restricted, with
   Tunnels: Read and Use, and nothing else. Copy it.
";

const INSTRUCTIONS: &str = "\
brain by omit is my memory and the context for my work. You have none of your own that counts.
- Before you answer or write anything about me, my work, my business, my clients or how I do things, search brain first and say which note you used.
- When I ask you to remember or note something, save it to brain.
- When we settle something worth keeping (a decision, a fact, how a job is done, a preference, a person), offer to save it to brain.
- When something in brain is wrong or out of date, offer to correct it.
- When I ask what needs my attention, check brain for what is due.";

fn in_chatgpt() -> String {
    format!(
        "\
Two more steps happen in ChatGPT:
3. Under Plugins, add a custom MCP server: choose Tunnel, pick yours, set authentication to
   none, and leave it unpublished. In a Business workspace only an owner or admin can do this.
4. Under Settings, Personalization, Custom instructions, add this below anything already there,
   or ChatGPT keeps what you ask it to remember in its own memory instead of brain:

{}

Then try one thing: in a new chat, ask ChatGPT \"What is due in brain?\". If it says it has no
such tool or cannot reach brain, step 3 is not done, or your workspace does not allow custom MCP
servers; ask its owner or admin. If it says brain's tool failed, run `brain status`.
",
        INSTRUCTIONS
            .lines()
            .map(|l| format!("   {l}"))
            .collect::<Vec<_>>()
            .join("\n")
    )
}

/// The steps for macOS and Linux, where brain sets nothing up.
pub fn manual_steps() -> String {
    format!(
        "\
brain sets up ChatGPT's tunnel itself only on Windows. On this computer, do it by hand:

You need a ChatGPT plan that allows a custom MCP server: OpenAI names Business, Enterprise and Edu.

{BROWSER_FIRST}3. Install tunnel-client from {CLIENT_PAGE}. Run this, paste the key and
   press return; nothing shows as you paste:

   (umask 077; read -rs k && printf %s \"$k\" > ~/.openai-tunnel-key)

   Then leave this running, with your tunnel id in place of tunnel_...:

   (umask 077; tunnel-client run \\
     --control-plane.tunnel-id tunnel_... \\
     --control-plane.api-key \"file:$HOME/.openai-tunnel-key\" \\
     --mcp.command \"'$HOME/.local/bin/brain' mcp --door other\" \\
     --health.unix-socket \"$HOME/.openai-tunnel.sock\")

   Closing that window, logging out or sleep stops it.

{}",
        in_chatgpt()
            .replacen("3. Under", "4. Under", 1)
            .replacen("4. Under Settings", "5. Under Settings", 1)
            .replace("step 3 is not", "step 4 is not")
    )
}

/// Everything the Windows setup needs from outside: kept apart so a test can give its own.
pub struct Setup<'a> {
    pub folder: PathBuf,
    pub brain: PathBuf,
    pub brain_home: Option<PathBuf>,
    pub task: String,
    pub user: String,
    pub scheduler: &'a Scheduler,
    /// Finds or installs `tunnel-client` for the folder.
    pub client: &'a dyn Fn(&Path, &mut dyn Write) -> anyhow::Result<PathBuf>,
    /// How long to wait for the tunnel to be running.
    pub wait: Duration,
}

/// The Windows setup, from the plan question to the running tunnel. Nothing is written before
/// the plan, the tunnel id and the key have all been given.
pub fn set_up(s: &Setup, ask: &mut dyn Ask, out: &mut dyn Write) -> anyhow::Result<()> {
    let saved = read_settings(&s.folder)?;
    // Asked once: a setup that is there already had its answer.
    if saved.is_none() {
        writeln!(
            out,
            "brain connects ChatGPT through OpenAI's Secure MCP Tunnel, which runs on this \
             computer from your login on.\n"
        )?;
        let plan = ask.line("Which ChatGPT plan do you have: Business, Enterprise or Edu? ")?;
        if !plan_allows(&plan) {
            anyhow::bail!(NO_PLAN);
        }
    }
    writeln!(out, "\n{BROWSER_FIRST}")?;
    let keep = |what: &str| format!(" (press return to keep the one saved{what})");
    let id = loop {
        let prompt = match &saved {
            Some(s) => format!("Tunnel id{}: ", keep(&format!(", {}", s.tunnel_id))),
            None => "Tunnel id: ".to_string(),
        };
        let typed = ask.line(&prompt)?;
        let typed = typed.trim();
        match (&saved, typed.is_empty()) {
            (Some(s), true) => break s.tunnel_id.clone(),
            _ if is_tunnel_id(typed) => break typed.to_string(),
            _ if typed.is_empty() => anyhow::bail!("no tunnel id was given, so nothing was set up"),
            _ => writeln!(
                out,
                "That is not a tunnel id. Copy it from platform.openai.com; it starts with tunnel_ \
                 and has 32 letters and digits after it."
            )?,
        }
    };
    let saved_key = std::fs::read_to_string(s.folder.join(KEY))
        .ok()
        .map(|k| k.trim().to_string())
        .filter(|k| is_key(k));
    let key = loop {
        let prompt = if saved_key.is_some() {
            format!("API key, which does not show as you paste it{}: ", keep(""))
        } else {
            "API key, which does not show as you paste it (right click pastes): ".to_string()
        };
        let typed = ask.hidden(&prompt)?;
        let typed = typed.trim();
        match (&saved_key, typed.is_empty()) {
            (Some(k), true) => break k.clone(),
            _ if is_key(typed) => break typed.to_string(),
            _ if typed.is_empty() => anyhow::bail!("no API key was given, so nothing was set up"),
            _ => writeln!(
                out,
                "That was not an API key, so it was not kept. Copy the key again and paste it."
            )?,
        }
    };
    let client = (s.client)(&s.folder, out)?;
    let settings = Settings {
        tunnel_id: id,
        client,
        brain: s.brain.clone(),
        task: s.task.clone(),
        brain_home: s.brain_home.clone(),
    };
    // A tunnel already running is ended first, so its files are free to replace and the new
    // settings are what starts.
    s.scheduler.end(&s.task)?;
    process::end_group(&group_name(&s.folder), Duration::from_secs(15))?;
    create_dir_user_only(&s.folder)?;
    write_user_only(&s.folder, KEY, key.as_bytes())?;
    write_user_only(&s.folder, SETTINGS, toml::to_string(&settings)?.as_bytes())?;
    files::remove(&s.folder.join(STATE))?;
    let definition = task::definition(
        "Runs OpenAI's tunnel-client for brain from your login on, so ChatGPT can reach brain. \
         `brain connect chatgpt --remove` takes it out.",
        &s.brain,
        &["chatgpt-tunnel".to_string(), s.folder.display().to_string()],
        &s.user,
    );
    s.scheduler
        .register(&s.task, &definition, &s.folder)
        .context("registering the scheduled task")?;
    s.scheduler
        .start(&s.task)
        .context("starting the scheduled task")?;
    writeln!(out, "\nStarting the tunnel...")?;
    if running_within(&s.folder, s.wait) {
        writeln!(out, "\n{}", in_chatgpt())?;
        writeln!(out, "The tunnel is running.")?;
        Ok(())
    } else {
        anyhow::bail!(
            "the tunnel did not start; {}",
            status_line(&s.folder).unwrap_or_else(|| "it said nothing".into())
        )
    }
}

/// Whether the supervisor has `tunnel-client` running within `wait`, and still running a moment
/// after, so a client that exits at once is not called running.
fn running_within(folder: &Path, wait: Duration) -> bool {
    let until = Instant::now() + wait;
    let up = || {
        Lock::is_held(&folder.join(LOCK))
            && read_state(folder).is_some_and(|s| s.state == "running" && s.tries == 0)
    };
    while Instant::now() < until {
        if up() {
            std::thread::sleep(Duration::from_secs(3));
            return up();
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    false
}

/// Ends the task, deletes it and everything `connect` wrote, and says each thing it took away; a
/// second run finds nothing and says nothing. A computer with no Task Scheduler (no `schtasks`)
/// has no task to take. Fails if the task or the folder is still there afterwards.
pub fn uninstall_from(
    folder: &Path,
    task: &str,
    scheduler: &Scheduler,
) -> anyhow::Result<Vec<String>> {
    let task = read_settings(folder)
        .ok()
        .flatten()
        .map_or_else(|| task.to_string(), |s| s.task);
    let registered = |what: &str| match scheduler.exists(&task) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        r => r.with_context(|| format!("asking Task Scheduler {what}")),
    };
    let had_task = registered("for the task")?;
    let had_folder = folder.exists();
    if had_task {
        scheduler
            .delete(&task)
            .context("deleting the scheduled task")?;
    }
    process::end_group(&group_name(folder), Duration::from_secs(15))?;
    remove_any(folder).with_context(|| format!("removing {}", folder.display()))?;
    anyhow::ensure!(
        !registered("whether the task is gone")?,
        "the scheduled task \"{task}\" is still registered"
    );
    anyhow::ensure!(!folder.exists(), "{} is still there", folder.display());
    let mut removed = Vec::new();
    if had_task {
        removed.push(format!(
            "removed the scheduled task \"{task}\", which started the ChatGPT tunnel at each login"
        ));
    }
    if had_folder {
        removed.push(format!(
            "removed {}: the tunnel's key, settings and log, and the tunnel-client brain installed",
            folder.display()
        ));
    }
    Ok(removed)
}

/// `--remove`: `uninstall_from`, said as one sentence.
pub fn remove(folder: &Path, task: &str, scheduler: &Scheduler) -> anyhow::Result<String> {
    let removed = uninstall_from(folder, task, scheduler)?;
    Ok(if removed.is_empty() {
        "The ChatGPT tunnel was not set up here, so there was nothing to remove.".to_string()
    } else {
        format!(
            "The ChatGPT tunnel is stopped, its scheduled task deleted, and the key and settings in {} removed. \
             Remove the custom MCP server in ChatGPT and delete the API key on platform.openai.com too.",
            folder.display()
        )
    })
}

/// Finds `tunnel-client` on PATH, or the one brain installed, or installs it from `pin` with
/// `fetch`, checked against the pin's SHA-256 before anything is written.
pub fn find_or_install(
    folder: &Path,
    pin: &Pin,
    fetch: &dyn Fn(&str) -> anyhow::Result<Vec<u8>>,
    out: &mut dyn Write,
) -> anyhow::Result<PathBuf> {
    for name in ["tunnel-client", "tunnel-client-runtime"] {
        if let Some(found) = process::find_on_path(name) {
            writeln!(out, "Using tunnel-client at {}.", found.display())?;
            return Ok(found);
        }
    }
    let dir = folder.join(CLIENT);
    let exe = dir.join(format!("{CLIENT}{}", std::env::consts::EXE_SUFFIX));
    if exe.is_file() {
        return Ok(exe);
    }
    anyhow::ensure!(
        std::env::consts::ARCH == "x86_64",
        "brain installs tunnel-client only on x64 Windows; install it from {CLIENT_PAGE}, put it on your PATH, and run this again"
    );
    writeln!(out, "Downloading OpenAI's tunnel-client...")?;
    let bytes = fetch(pin.url).with_context(|| {
        format!("downloading tunnel-client; install it from {CLIENT_PAGE} and put it on your PATH instead")
    })?;
    let got = hex(&Sha256::digest(&bytes));
    anyhow::ensure!(
        got == pin.sha256,
        "the tunnel-client download has SHA-256 {got}, not the {} brain expects, so it was not installed; \
         install it from {CLIENT_PAGE} and put it on your PATH instead",
        pin.sha256
    );
    let mut zip = zip::ZipArchive::new(io::Cursor::new(bytes))
        .context("reading the tunnel-client archive")?;
    create_dir_user_only(folder)?;
    let staged = folder.join(format!(".{CLIENT}-new"));
    remove_any(&staged)?;
    files::create_dir_private(&staged)?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name()?.to_string();
        anyhow::ensure!(
            !name.is_empty() && !name.contains(['/', '\\', ':']) && name != ".." && name != ".",
            "the tunnel-client archive holds {name}, which is not a plain file name"
        );
        let mut body = Vec::new();
        io::Read::read_to_end(&mut entry, &mut body)?;
        write_atomic(&staged, Path::new(&name), &body, Privacy::Private)?;
    }
    anyhow::ensure!(
        staged.join(exe.file_name().unwrap_or_default()).is_file(),
        "the tunnel-client archive holds no {}",
        exe.display()
    );
    remove_any(&dir)?;
    files::rename_within(
        folder,
        Path::new(&format!(".{CLIENT}-new")),
        Path::new(CLIENT),
    )?;
    writeln!(out, "Installed tunnel-client in {}.", dir.display())?;
    Ok(exe)
}

/// Downloads `url` through the client brain's own updates download with.
pub fn fetch(url: &str) -> anyhow::Result<Vec<u8>> {
    use self_update::http_client::HttpClient;
    anyhow::ensure!(url.starts_with("https://"), "{url} is not HTTPS");
    let response = self_update::http_client::ReqwestClient::default().get(
        url,
        &self_update::http::HeaderMap::new(),
        Some(Duration::from_secs(300)),
    )?;
    let mut bytes = Vec::new();
    io::Read::read_to_end(&mut response.body(), &mut bytes)?;
    Ok(bytes)
}

/// `tunnel-client` splits its MCP command the way a Unix shell does, where a bare backslash is
/// dropped.
pub fn mcp_command(brain: &Path) -> String {
    let mut s = String::new();
    for c in brain.to_string_lossy().chars() {
        if c == '\\' || c == '\'' || c == '"' || c.is_whitespace() {
            s.push('\\');
        }
        s.push(c);
    }
    s + " mcp --door other"
}

/// The arguments `tunnel-client` runs with: the key by its file, never itself, and the status
/// page on a socket in the folder rather than on a port any user of the computer can reach.
pub fn client_args(folder: &Path, settings: &Settings) -> Vec<String> {
    vec![
        "run".into(),
        "--control-plane.tunnel-id".into(),
        settings.tunnel_id.clone(),
        "--control-plane.api-key".into(),
        format!("file:{}", folder.join(KEY).display()),
        "--mcp.command".into(),
        mcp_command(&settings.brain),
        "--health.unix-socket".into(),
        folder.join(SOCKET).display().to_string(),
    ]
}

fn log_line(log: &mut std::fs::File, line: &str) {
    let _ = writeln!(log, "brain: {line}");
}

/// How a supervisor run ended.
#[derive(Debug, PartialEq)]
pub enum Ended {
    /// Another supervisor holds the folder.
    Already,
    /// `tunnel-client` ended early `tries` times in a row.
    Bound(u32),
}

/// Runs `tunnel-client` with the folder's settings, and starts it again each time it ends, after
/// a wait that doubles while it keeps ending early, until `backoff.tries` starts in a row ended
/// early. Every start, the first included, clears the socket a run left and writes the state.
pub fn supervise(
    folder: &Path,
    backoff: &Backoff,
    sleep: &dyn Fn(Duration),
) -> anyhow::Result<Ended> {
    let Some(_lock) = Lock::try_acquire(&folder.join(LOCK))? else {
        return Ok(Ended::Already);
    };
    let settings = read_settings(folder)?.with_context(|| {
        format!(
            "{} holds no settings; run `brain connect chatgpt`",
            folder.display()
        )
    })?;
    let mut tries = 0;
    loop {
        let log_path = folder.join(LOG);
        if std::fs::metadata(&log_path).is_ok_and(|m| m.len() > LOG_LIMIT) {
            files::replace_file(&log_path, &folder.join(format!("{LOG}.old")))?;
        }
        let mut log = open_append_user_only(&log_path)?;
        files::remove(&folder.join(SOCKET))?;
        let mut command = std::process::Command::new(&settings.client);
        command
            .args(client_args(folder, &settings))
            .stdin(std::process::Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log.try_clone()?);
        if let Some(home) = &settings.brain_home {
            command.env("BRAIN_HOME", home);
        }
        process::without_window(&mut command);
        log_line(&mut log, "starting tunnel-client");
        let started = Instant::now();
        let ended = match command.spawn() {
            Ok(mut child) => {
                write_state(
                    folder,
                    &State {
                        state: "running".into(),
                        tries,
                        ended: None,
                    },
                )?;
                match child.wait() {
                    Ok(status) => format!("tunnel-client ended ({status})"),
                    Err(e) => format!("tunnel-client could not be waited for: {e}"),
                }
            }
            Err(e) => format!(
                "tunnel-client at {} did not start: {e}",
                settings.client.display()
            ),
        };
        if started.elapsed() >= backoff.healthy {
            tries = 0;
        }
        tries += 1;
        if tries >= backoff.tries {
            log_line(
                &mut log,
                &format!("{ended}; it ended early {tries} times in a row, so it is left stopped"),
            );
            write_state(
                folder,
                &State {
                    state: "stopped".into(),
                    tries,
                    ended: Some(ended),
                },
            )?;
            return Ok(Ended::Bound(tries));
        }
        let wait = backoff.delay(tries);
        log_line(
            &mut log,
            &format!("{ended}; starting it again in {} seconds", wait.as_secs()),
        );
        write_state(
            folder,
            &State {
                state: "waiting".into(),
                tries,
                ended: Some(ended),
            },
        )?;
        drop(log);
        sleep(wait);
    }
}

/// The scheduled task's entry: no window of its own, in the group `remove` and an update end, and
/// the supervisor.
pub fn run_task(folder: &Path) -> anyhow::Result<()> {
    process::leave_own_console();
    // Without the group an update cannot end tunnel-client with it, and says so when the swap
    // fails; the tunnel still runs.
    let _group = Group::join(&group_name(folder))
        .inspect_err(|e| {
            if let Ok(mut log) = open_append_user_only(&folder.join(LOG)) {
                log_line(
                    &mut log,
                    &format!("could not join the tunnel's process group: {e}"),
                );
            }
        })
        .ok();
    match supervise(folder, &BACKOFF, &std::thread::sleep)? {
        Ended::Already | Ended::Bound(_) => Ok(()),
    }
}

/// What `brain status` says of the tunnel, or nothing when it is not set up.
pub fn status_line(folder: &Path) -> Option<String> {
    read_settings(folder).ok().flatten()?;
    let log = folder.join(LOG);
    let held = Lock::is_held(&folder.join(LOCK));
    let state = read_state(folder);
    Some(match state {
        Some(s) if held && s.state == "running" => "the ChatGPT tunnel is running".to_string(),
        Some(s) if held && s.state == "waiting" => format!(
            "the ChatGPT tunnel stopped and starts again soon (try {} of {}); its log is {}",
            s.tries + 1,
            BACKOFF.tries,
            log.display()
        ),
        Some(s) if s.state == "stopped" => format!(
            "the ChatGPT tunnel stopped after ending early {} times in a row; its log is {}. It \
             starts again at your next login, or when you run `brain connect chatgpt` again",
            s.tries,
            log.display()
        ),
        _ => "the ChatGPT tunnel is not running; it starts at your next login, or when you run \
              `brain connect chatgpt` again"
            .to_string(),
    })
}

/// The tunnel stopped for an update; starting it again when dropped.
pub struct Held {
    scheduler: Scheduler,
    task: String,
}

impl Drop for Held {
    fn drop(&mut self) {
        match self.scheduler.start(&self.task) {
            Ok(()) => eprintln!("Started the ChatGPT tunnel again."),
            Err(e) => eprintln!(
                "{}",
                crate::out::terminal(&format!(
                    "the ChatGPT tunnel did not start again: {e}; it starts at your next login"
                ))
            ),
        }
    }
}

/// Stops the tunnel while the install it runs from is replaced, when it runs. Nothing set up,
/// or nothing running, holds nothing.
pub fn hold(folder: &Path) -> anyhow::Result<Option<Held>> {
    let Some(settings) = read_settings(folder)? else {
        return Ok(None);
    };
    let group = group_name(folder);
    let lock = folder.join(LOCK);
    if !process::group_exists(&group) && !Lock::is_held(&lock) {
        return Ok(None);
    }
    eprintln!("Stopping the ChatGPT tunnel while brain is replaced...");
    let scheduler = scheduler();
    scheduler.end(&settings.task)?;
    process::end_group(&group, Duration::from_secs(30))?;
    let until = Instant::now() + Duration::from_secs(30);
    while Lock::is_held(&lock) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(Some(Held {
        scheduler,
        task: settings.task,
    }))
}

/// The hold an update of the install under `dirs` passes, so a tunnel running from it stops for
/// the swap and starts again after.
pub fn update_hold(dirs: &Dirs) -> update::Hold {
    let folder = folder(dirs);
    std::sync::Arc::new(move || Ok(hold(&folder)?.map(|h| Box::new(h) as Box<dyn Send>)))
}

/// `brain connect chatgpt`.
pub fn connect(dirs: &Dirs) -> anyhow::Result<()> {
    if !task::SUPPORTED {
        print!("{}", manual_steps());
        return Ok(());
    }
    let install = update::install_dir(&dirs.bin);
    anyhow::ensure!(
        update::runs_from(&install),
        "run the installed brain, in {}, so the tunnel keeps working after an update",
        install.display()
    );
    let folder = folder(dirs);
    let own_home = std::env::var_os("BRAIN_HOME").is_some();
    let scheduler = scheduler();
    let find =
        |folder: &Path, out: &mut dyn Write| find_or_install(folder, &CLIENT_PIN, &fetch, out);
    let setup = Setup {
        task: task_name(&folder, own_home),
        brain: install.join(update::exe_name()),
        brain_home: std::env::var_os("BRAIN_HOME").map(PathBuf::from),
        user: task::current_user()?,
        scheduler: &scheduler,
        client: &find,
        wait: Duration::from_secs(20),
        folder,
    };
    set_up(&setup, &mut Terminal, &mut io::stdout())
}

/// `brain connect chatgpt --remove`.
pub fn disconnect(dirs: &Dirs) -> anyhow::Result<()> {
    if !task::SUPPORTED {
        println!(
            "brain sets up ChatGPT's tunnel only on Windows, so there is nothing of it to remove \
             here; stop tunnel-client where you started it."
        );
        return Ok(());
    }
    let folder = folder(dirs);
    let own_home = std::env::var_os("BRAIN_HOME").is_some();
    println!(
        "{}",
        remove(&folder, &task_name(&folder, own_home), &scheduler())?
    );
    Ok(())
}

/// `brain uninstall`: takes out what brain set up outside its own install, which in this release
/// is the ChatGPT tunnel's login task, its settings and its files, and says what it removed and
/// what it left.
pub fn uninstall(dirs: &Dirs) -> anyhow::Result<()> {
    let folder = folder(dirs);
    let own_home = std::env::var_os("BRAIN_HOME").is_some();
    let removed = uninstall_from(&folder, &task_name(&folder, own_home), &scheduler())?;
    if removed.is_empty() {
        println!("Nothing brain set up to start at login was here, so nothing was removed.");
    } else {
        for line in &removed {
            println!("{}", crate::out::terminal(line));
        }
        println!(
            "Remove the custom MCP server in ChatGPT and delete the API key on platform.openai.com \
             yourself; brain cannot reach either."
        );
    }
    println!(
        "brain itself, its data folder and your notes are left as they are, so nothing starts brain at \
         login any more and deleting brain leaves nothing behind."
    );
    Ok(())
}
