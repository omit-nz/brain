//! `brain connect`: registers the installed brain as an AI tool's MCP server, and for Claude Code
//! its hooks as a plugin, through that tool's own commands, so brain never edits another app's
//! settings. The two files it writes in another app's folder are Codex's: a marked block in
//! AGENTS.md, and brain's own entries in `hooks.json`.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};

use anyhow::Context;
use brain::update;
use brain_index::callers::NewCaller;
use brain_index::store::{Store, Updating};
use brain_note::floor::{Tier, floors_enabled};
use brain_note::norm::normalise;
use brain_platform::clock::{Clock, SystemClock};
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Privacy, create_dir_private, is_folder, is_link, write_atomic};
use brain_platform::{process, service};
use serde_json::Value;

use crate::callers;
use crate::config::Config;
use crate::plugin;

/// What the person said of the seat they are connecting: the tool is a caller of this kind from
/// then on, whatever it or its model says of itself.
#[derive(Default)]
pub struct Seat {
    /// The account's provider; the tool's own when not given.
    pub provider: Option<String>,
    /// What the person asked for; none, with no provider or person either, keeps the seat the
    /// config folder already has.
    pub tier: Option<Tier>,
    pub person: Option<String>,
    /// The folder the seat's sessions are kept in, or `none`.
    pub sessions: Option<String>,
}

impl Seat {
    /// Whether the person said anything of the seat, which only floors give a meaning.
    pub fn named(&self) -> bool {
        self.provider.is_some()
            || self.tier.is_some()
            || self.person.is_some()
            || self.sessions.is_some()
    }
}

/// Where a tool keeps itself, which the id it is given is tied to.
struct Tool {
    name: &'static str,
    provider: &'static str,
    config: Option<PathBuf>,
    /// Where it keeps its sessions.
    sessions: Option<PathBuf>,
}

fn home_folder() -> anyhow::Result<PathBuf> {
    std::env::home_dir().context("this computer names no home folder")
}

/// The caller a connect minted, and the live callers of the same seat it is to replace.
struct Pinned {
    id: Option<String>,
    replaced: Vec<String>,
    /// The tier of the live seat this connect kept as it was, when the person named none.
    kept: Option<Tier>,
}

impl Pinned {
    /// No one: the tool is registered as every release before callers registered it.
    fn no_one() -> Pinned {
        Pinned {
            id: None,
            replaced: Vec::new(),
            kept: None,
        }
    }

    fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    /// Once the tool is registered: with the new id it is the one in use, so the seat it replaced is
    /// no one's and its staged folders go. Registered or not, a failed connect leaves the old seat
    /// as it was and the new id, which no tool carries, revoked.
    fn settle(&self, dirs: &Dirs, registered: bool) -> anyhow::Result<()> {
        let Some(id) = &self.id else {
            return Ok(());
        };
        let store = Store::open(&dirs.data)?;
        let gone = if registered {
            self.replaced.as_slice()
        } else {
            std::slice::from_ref(id)
        };
        for old in gone {
            store.revoke_caller(old)?;
            plugin::unstage(dirs, old);
        }
        if let Some(tier) = self.kept.filter(|_| registered) {
            println!("kept the {} seat on this folder", tier.as_str());
        }
        Ok(())
    }
}

/// Pins the seat as a caller, where `tool` says what the tool is. While floors are off nothing is
/// pinned, so a tool is registered as it always was. A connect before brain is set up has no store
/// to mint into: the tool is registered as no one in particular, and that is said. Above `consumer`
/// there is nothing to fall back to, so it is refused.
fn pin(
    dirs: &Dirs,
    tool: impl FnOnce() -> anyhow::Result<Tool>,
    seat: &Seat,
    how: &str,
) -> anyhow::Result<Pinned> {
    if !floors_enabled() {
        return Ok(Pinned::no_one());
    }
    let tool = &tool()?;
    if let Some(provider) = &seat.provider {
        callers::name("provider", provider)?;
    }
    if let Some(person) = &seat.person {
        callers::name("person", person)?;
    }
    // Kept as the person wrote it, less a trailing slash, and compared by its key.
    let config = tool
        .config
        .as_deref()
        .map(|c| c.components().collect::<PathBuf>().display().to_string());
    let store = match Store::open(&dirs.data) {
        Ok(store) => Some(store),
        Err(e) if e.is::<Updating>() => None,
        Err(e) => return Err(e),
    };
    // With no tier, provider or person named, a connect on a folder that has a live seat is a
    // refresh of it: the seat is what it was, and nothing is raised.
    let held = match (&store, &config) {
        (Some(store), Some(config))
            if seat.tier.is_none() && seat.provider.is_none() && seat.person.is_none() =>
        {
            store
                .callers()?
                .into_iter()
                .rev()
                .find(|row| !row.revoked && row.sits_on(Path::new(config)))
        }
        _ => None,
    };
    let (tier, provider, person, sessions) = match &held {
        Some(row) => (
            row.tier,
            row.provider.as_str(),
            row.person.as_deref(),
            seat.sessions.as_deref().or(row.sessions_root.as_deref()),
        ),
        None => (
            seat.tier.unwrap_or(Tier::Consumer),
            seat.provider.as_deref().unwrap_or(tool.provider),
            seat.person.as_deref(),
            seat.sessions.as_deref(),
        ),
    };
    callers::name("provider", provider)?;
    let home = home_folder()?;
    let sessions = callers::check_sessions(tier, sessions, tool.sessions.as_deref(), &home)?;
    let sessions = sessions.as_deref();
    let Some(store) = store else {
        // Above `consumer` there is nothing to fall back to, so it is refused.
        anyhow::ensure!(
            tier == Tier::Consumer,
            "brain is not set up yet; set it up, then connect this tool again"
        );
        eprintln!(
            "brain is not set up yet, so this tool is not pinned to a caller and reads only what is open; run `{how}` again once it is."
        );
        return Ok(Pinned::no_one());
    };
    let new = NewCaller {
        provider,
        tool: tool.name,
        tier,
        person,
        config_dir: config.as_deref(),
        sessions_root: sessions,
    };
    // A person or another provider's name is a claim a floor's lists meet, so it raises trust as
    // a tier does; a provider that is the tool's own claims nothing more than the default. A seat
    // kept as it was claims nothing new, unless the person names another session root for it.
    let unchanged = held
        .as_ref()
        .is_some_and(|row| sessions == row.sessions_root.as_deref());
    if !unchanged && (tier > Tier::Consumer || person.is_some() || provider != tool.provider) {
        let shows = format!(
            "Connecting {how} as a caller that may read what is floored at {tier} and below, for the provider and person named.\nProvider: {provider}\nTier:     {tier}\nPerson:   {person}\nConfig:   {config}\nSessions: {sessions}",
            tier = tier.as_str(),
            person = person.unwrap_or("any"),
            config = config.as_deref().unwrap_or("-"),
            sessions = sessions.unwrap_or("-"),
        );
        let label = format!("{provider}/{}", tier.as_str());
        callers::confirm(
            callers::at_terminal(),
            &mut std::io::stdin().lock(),
            &mut std::io::stdout(),
            &shows,
            &label,
        )?;
    }
    let now = SystemClock.now().to_string();
    let (id, replaced) = callers::mint(&store, &new, &now)?;
    Ok(Pinned {
        id: Some(id),
        replaced,
        kept: held.map(|row| row.tier),
    })
}

/// The installed brain, which every door runs, so an update reaches every door at once.
pub fn installed(dirs: &Dirs) -> anyhow::Result<PathBuf> {
    let exe = update::install_dir(&dirs.bin).join(update::exe_name());
    anyhow::ensure!(
        exe.is_file(),
        "brain is not installed at {}; {} first",
        exe.display(),
        service::HOW_TO_INSTALL
    );
    Ok(exe)
}

/// `brain connect claude-code`: `claude mcp add` at user scope, and the plugin.
pub fn claude_code(
    dirs: &Dirs,
    name: Option<&str>,
    indexes: &[PathBuf],
    seat: &Seat,
) -> anyhow::Result<()> {
    let exe = prepare(dirs, name, indexes)?;
    let tool = || {
        let config = callers::claude_folder()?;
        Ok(Tool {
            name: "claude-code",
            provider: "anthropic",
            sessions: Some(config.join("projects")),
            config: Some(config),
        })
    };
    let caller = pin(dirs, tool, seat, "brain connect claude-code")?;
    let registered = register("claude", &["--scope", "user"], caller.id(), |add| {
        add.args(["brain", "--"]).arg(&exe);
        serve(add, "claude-code", name, caller.id());
    })
    .context("running claude; is Claude Code installed and on your PATH?")
    .and_then(|status| {
        // The remove above has already run, so a brain connected before is gone too.
        anyhow::ensure!(
            status.success(),
            "claude mcp add failed ({status}); brain is not connected to Claude Code now, so run brain connect claude-code again"
        );
        Ok(())
    });
    caller.settle(dirs, registered.is_ok())?;
    registered?;
    hooks(dirs, &exe, caller.id()).context(
        "Claude Code can search your brain, but the hooks are not connected; run brain connect claude-code again",
    )?;
    println!("Claude Code can now search your brain; start a new session.");
    Ok(())
}

/// `brain connect codex`: the MCP server, brain's block in Codex's AGENTS.md and brain's two hooks
/// in its `hooks.json`. Until the person trusts the hooks in `/hooks`, Codex skips them, so the
/// first call of the server is still given what a session starts with.
pub fn codex(
    dirs: &Dirs,
    name: Option<&str>,
    indexes: &[PathBuf],
    seat: &Seat,
) -> anyhow::Result<()> {
    let exe = prepare(dirs, name, indexes)?;
    let tool = || {
        let home = crate::codex_agents::home()?;
        Ok(Tool {
            name: "codex",
            provider: "openai",
            sessions: Some(home.join("sessions")),
            config: Some(home),
        })
    };
    let caller = pin(dirs, tool, seat, "brain connect codex")?;
    let registered = register(codex_program(), &[], caller.id(), |add| {
        add.arg("brain");
        for place in codex_places(caller.id()) {
            add.args(["--env", &place]);
        }
        add.arg("--").arg(&exe);
        serve(add, "other", name, caller.id());
    })
    .context("running codex; is Codex installed and on your PATH?")
    .and_then(|status| {
        anyhow::ensure!(
            status.success(),
            "codex mcp add failed ({status}); brain is not connected to Codex now, so run brain connect codex again"
        );
        Ok(())
    });
    caller.settle(dirs, registered.is_ok())?;
    registered?;
    // Neither needs the other, so one that cannot be added does not cost the person the other.
    let instructions = crate::codex_agents::connect().context(
        "Codex can search your brain, but its instructions are not added; once the cause that follows is put right, run brain connect codex again",
    );
    let hooks = codex_hooks(&exe, caller.id()).context(
        "Codex can search your brain, but the hooks are not connected; once the cause that follows is put right, run brain connect codex again",
    );
    every([instructions, hooks])?;
    println!("Codex can now search your brain; start a new session.");
    Ok(())
}

/// The variables a Codex entry carries. Codex starts a server with few of its variables, and an id
/// is good only on the folder the server is told it runs on.
fn codex_places(caller: Option<&str>) -> Vec<String> {
    let home = caller.and(std::env::var("CODEX_HOME").ok());
    let home = home.filter(|h| !h.is_empty());
    let home = home.map(|h| format!("CODEX_HOME={h}"));
    places().into_iter().chain(home).collect()
}

/// Codex's `codex`: the one `BRAIN_CODEX` names (so no test runs the real one), else the one on
/// the PATH.
fn codex_program() -> std::ffi::OsString {
    std::env::var_os("BRAIN_CODEX").unwrap_or_else(|| "codex".into())
}

/// Whether Codex is on this computer, where a connect would run it.
pub fn codex_found() -> bool {
    process::found(codex_program()).is_some()
}

/// What Codex's own config holds under brain's name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodexEntry {
    Missing,
    /// The config is there and cannot be read, so it may hold one.
    Unreadable,
    /// Made by hand, or by a connect that set it another way: a plain connect would change it.
    Other,
    /// As a plain `brain connect codex` would leave it, its instructions and hooks too.
    Connected,
}

pub fn codex_entry(dirs: &Dirs) -> CodexEntry {
    let Ok(home) = crate::codex_agents::home() else {
        return CodexEntry::Missing;
    };
    match codex_brain(&home) {
        Err(_) => CodexEntry::Unreadable,
        Ok(None) => CodexEntry::Missing,
        Ok(Some(entry)) if codex_as_set(dirs, &home, &entry) == Some(true) => CodexEntry::Connected,
        Ok(Some(_)) => CodexEntry::Other,
    }
}

/// The `brain` entry of Codex's `config.toml`, if it has one; an error when the file is there and
/// cannot be read.
fn codex_brain(home: &Path) -> anyhow::Result<Option<toml::Value>> {
    let text = match std::fs::read_to_string(home.join("config.toml")) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let config: toml::Table = text.trim_start_matches('\u{feff}').parse()?;
    let servers = config.get("mcp_servers");
    Ok(servers.and_then(|s| s.get("brain")).cloned())
}

/// The id `args` start brain's server with.
fn caller_in<'a>(args: &[&'a str]) -> Option<&'a str> {
    let at = args.iter().position(|a| *a == "--caller")?;
    args.get(at + 1).copied()
}

/// Whether a plain connect would leave `entry`, brain's instructions and its hooks as they are,
/// but for the id a pinned one is given anew. What the person set beside brain's own keys, such
/// as `disabled_tools`, is theirs and does not count. `None` where brain cannot tell.
fn codex_as_set(dirs: &Dirs, home: &Path, entry: &toml::Value) -> Option<bool> {
    let exe = installed(dirs).ok()?;
    let args: Vec<&str> = match entry.get("args") {
        Some(args) => args
            .as_array()?
            .iter()
            .map(|a| a.as_str())
            .collect::<Option<_>>()?,
        None => Vec::new(),
    };
    let caller = caller_in(&args);
    let seated = match caller {
        Some(id) if floors_enabled() => {
            let row = Store::open(&dirs.data).ok()?.caller(id).ok()??;
            !row.revoked && row.tool == "codex" && row.sits_on(home)
        }
        caller => caller.is_none() && !floors_enabled(),
    };
    let mut ours = Command::new(&exe);
    serve(&mut ours, "other", None, caller);
    let env: BTreeSet<String> = match entry.get("env") {
        Some(env) => env
            .as_table()?
            .iter()
            .map(|(name, value)| Some(format!("{name}={}", value.as_str()?)))
            .collect::<Option<_>>()?,
        None => BTreeSet::new(),
    };
    Some(
        seated
            && entry.get("command")?.as_str()? == exe.to_str()?
            && ours.get_args().eq(args.iter().map(std::ffi::OsStr::new))
            && env == codex_places(caller).into_iter().collect()
            && entry.get("url").is_none()
            && entry.get("enabled").and_then(toml::Value::as_bool) != Some(false)
            && crate::codex_agents::connected()
            && codex_hooks_as_set(&exe, home, caller)?,
    )
}

/// Whether a connect would leave brain's hooks in Codex's `hooks.json` as they are: its two are
/// there already, whatever hooks of the person's are around them, or brain leaves the file alone.
fn codex_hooks_as_set(exe: &Path, home: &Path, caller: Option<&str>) -> Option<bool> {
    let (start, prompt) = codex_hook_commands(exe, caller).ok()?;
    Some(match codex_hooks_merged(home, &start, &prompt) {
        Ok((Some(text), merged)) => same_brain_hooks(&text, &merged, &start, &prompt),
        Ok((None, _)) => false,
        Err(_) => true,
    })
}

/// Whether `held` has brain's hooks just as `merged`, what a connect would write over it, does.
fn same_brain_hooks(held: &str, merged: &str, start: &str, prompt: &str) -> bool {
    let ours = |t: &str| Some(brains_codex_hooks(&hooks_root(t)?, start, prompt));
    ours(merged) == ours(held)
}

/// Whether Codex, reading `held`, runs each hook `merged` has of brain's, at the same times.
/// Another brain's beside them, or a timeout the person set, does not stop it.
fn runs_brain_hooks(held: &str, merged: &str, start: &str, prompt: &str) -> bool {
    let runs = |t: &str| -> Option<Vec<(String, Value, Value)>> {
        let hooks = brains_codex_hooks(&hooks_root(t)?, start, prompt).into_iter();
        Some(
            hooks
                .map(|(on, at, h)| (on, at, h["command"].clone()))
                .collect(),
        )
    };
    match (runs(held), runs(merged)) {
        (Some(held), Some(wanted)) => wanted.iter().all(|hook| held.contains(hook)),
        _ => false,
    }
}

fn hooks_root(text: &str) -> Option<Value> {
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
}

/// What Codex's `hooks.json` holds, if it is there, and what a connect would write in its place;
/// or, where brain leaves the file alone, why, as the person is told.
fn codex_hooks_merged(
    home: &Path,
    start: &str,
    prompt: &str,
) -> Result<(Option<String>, String), String> {
    let file = home.join("hooks.json");
    let alone = |what: &Path, why: &str| {
        format!(
            "{} {why}, so brain left it alone and Codex runs none of brain's hooks.",
            what.display()
        )
    };
    for link in [home, &file] {
        if is_link(link) {
            return Err(alone(link, "is a link"));
        }
    }
    let kept = match std::fs::read_to_string(&file) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => return Err(alone(&file, "cannot be read as text")),
    };
    match merge_codex_hooks(kept.as_deref(), start, prompt, floors_enabled()) {
        Some(merged) => Ok((kept, merged)),
        None => Err(alone(&file, "is not a hooks file brain can read")),
    }
}

/// What to tell the person of a connected Codex whose `hooks.json` a connect would leave alone, or
/// `None` where there is nothing to: it would not, or the file is reached through a link and holds
/// what a connect would write, whatever else is there.
pub fn codex_hooks_left_alone(dirs: &Dirs) -> Option<String> {
    let home = crate::codex_agents::home().ok()?;
    let entry = codex_brain(&home).ok()??;
    let args = entry.get("args").and_then(toml::Value::as_array);
    let args: Vec<&str> = args
        .into_iter()
        .flatten()
        .filter_map(|a| a.as_str())
        .collect();
    let (start, prompt) = codex_hook_commands(&installed(dirs).ok()?, caller_in(&args)).ok()?;
    let said = codex_hooks_merged(&home, &start, &prompt).err()?;
    let file = home.join("hooks.json");
    if !is_link(&home) && !is_link(&file) {
        return Some(said);
    }
    let runs = std::fs::read_to_string(&file).is_ok_and(|held| {
        merge_codex_hooks(Some(&held), &start, &prompt, floors_enabled())
            .is_some_and(|merged| runs_brain_hooks(&held, &merged, &start, &prompt))
    });
    (!runs).then(|| {
        format!(
            "{} does not hold both of brain's hooks as this brain writes them, and brain writes \
             none through a link, so Codex may run neither.",
            file.display()
        )
    })
}

/// Brain's own hooks in `root`, each with its event and the matcher it runs under.
fn brains_codex_hooks(root: &Value, start: &str, prompt: &str) -> Vec<(String, Value, Value)> {
    let mut found = Vec::new();
    for (event, command) in [("SessionStart", start), ("UserPromptSubmit", prompt)] {
        for entry in root["hooks"][event].as_array().into_iter().flatten() {
            for hook in entry["hooks"].as_array().into_iter().flatten() {
                let runs = hook["command"].as_str();
                if runs.is_some_and(|c| is_brains(c, command, floors_enabled())) {
                    found.push((event.into(), entry["matcher"].clone(), hook.clone()));
                }
            }
        }
    }
    found
}

/// The commands Codex runs at session start and at each prompt.
fn codex_hook_commands(exe: &Path, caller: Option<&str>) -> anyhow::Result<(String, String)> {
    let path = plugin::quotable(exe)?;
    let windows = std::env::consts::FAMILY == "windows";
    let command = |point| hook_command(path, point, windows, caller);
    Ok((command("session-start"), command("prompt")))
}

/// Brain's hooks in `$CODEX_HOME/hooks.json`, the rest of the file as it was. Codex has no command
/// to add one, and skips a hook until the person trusts it in `/hooks`. A file brain cannot read
/// as Codex's hooks is left alone, and said.
fn codex_hooks(exe: &Path, caller: Option<&str>) -> anyhow::Result<()> {
    let (start, prompt) = codex_hook_commands(exe, caller)?;
    knows_hooks(exe)?;
    let home = crate::codex_agents::home()?;
    let merged = match codex_hooks_merged(&home, &start, &prompt) {
        Ok((_, merged)) => merged,
        Err(said) => {
            eprintln!("{said}");
            return Ok(());
        }
    };
    if !is_folder(&home) {
        create_dir_private(&home)?;
    }
    write_atomic(
        &home,
        Path::new("hooks.json"),
        merged.as_bytes(),
        Privacy::Normal,
    )
    .with_context(|| format!("writing {}", home.join("hooks.json").display()))?;
    println!("Open /hooks in Codex once and trust brain's two hooks; until then Codex skips them.");
    Ok(())
}

/// The command Codex runs for one point. On Windows Codex runs it in PowerShell, where a quoted
/// path alone is a string and runs nothing, so the call operator goes first, and single quotes
/// keep PowerShell from expanding a `$` or backtick in the path.
fn hook_command(path: &str, point: &str, windows: bool, caller: Option<&str>) -> String {
    let caller = caller
        .map(|id| format!(" --caller {id}"))
        .unwrap_or_default();
    if windows {
        format!("& '{path}' hook --door codex{caller} {point}")
    } else {
        format!("'{path}' hook --door codex{caller} {point} || true")
    }
}

/// `existing` with brain's entry for each of its two events replaced by one running `start` or
/// `prompt`, and every other hook as it was; `None` when it is not a hooks file brain can add to.
fn merge_codex_hooks(
    existing: Option<&str>,
    start: &str,
    prompt: &str,
    callers: bool,
) -> Option<String> {
    use serde_json::{Value, json};
    let mut root: Value = match existing
        .map(|t| t.trim_start_matches('\u{feff}'))
        .filter(|t| !t.trim().is_empty())
    {
        Some(text) => serde_json::from_str(text).ok()?,
        None => json!({}),
    };
    let hooks = root
        .as_object_mut()?
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()?;
    let events = [
        ("SessionStart", start, Some("startup|resume")),
        ("UserPromptSubmit", prompt, None),
    ];
    for (event, command, matcher) in events {
        let list = hooks.entry(event).or_insert_with(|| json!([]));
        let list = list.as_array_mut()?;
        drop_brains(list, command, callers);
        let mut ours = json!({"hooks": [{"type": "command", "command": command, "timeout": 5}]});
        if let Some(matcher) = matcher {
            ours["matcher"] = json!(matcher);
        }
        list.push(ours);
    }
    serde_json::to_string_pretty(&root).ok().map(|t| t + "\n")
}

/// `list` without brain's hook for the point `command` runs. A hook of the person's that shares
/// an entry with brain's stays in it; an entry brain emptied goes, one that was empty already stays.
fn drop_brains(list: &mut Vec<serde_json::Value>, command: &str, callers: bool) {
    use serde_json::Value;
    list.retain_mut(|entry| {
        let Some(inner) = entry.get_mut("hooks").and_then(Value::as_array_mut) else {
            return true;
        };
        let before = inner.len();
        inner.retain(|h| {
            !h.get("command")
                .and_then(Value::as_str)
                .is_some_and(|c| is_brains(c, command, callers))
        });
        inner.len() == before || !inner.is_empty()
    });
}

/// `existing` without brain's two hooks, an event they leave empty going too; `None` when it
/// holds neither, and an error when it is not a hooks file, so brain cannot tell.
fn unmerge_codex_hooks(existing: &str) -> anyhow::Result<Option<String>> {
    use serde_json::Value;
    let text = existing.trim_start_matches('\u{feff}');
    if text.trim().is_empty() {
        return Ok(None);
    }
    let mut root: Value = serde_json::from_str(text)?;
    let Some(hooks) = root
        .as_object_mut()
        .context("not a JSON object")?
        .get_mut("hooks")
    else {
        return Ok(None);
    };
    let hooks = hooks.as_object_mut().context("hooks is not an object")?;
    let before = hooks.clone();
    for (event, point) in [
        ("SessionStart", "session-start"),
        ("UserPromptSubmit", "prompt"),
    ] {
        let Some(list) = hooks.get_mut(event) else {
            continue;
        };
        let list = list
            .as_array_mut()
            .with_context(|| format!("{event} is not a list"))?;
        let held = list.len();
        drop_brains(list, &hook_command("brain", point, false, None), true);
        if list.is_empty() && held > 0 {
            // `remove` would move the person's last event into this one's place.
            hooks.shift_remove(event);
        }
    }
    if *hooks == before {
        return Ok(None);
    }
    Ok(Some(serde_json::to_string_pretty(&root)? + "\n"))
}

/// `brain connect codex --remove`: the seat revoked, brain's block out of AGENTS.md, its two hooks
/// out of `hooks.json` and its server out of Codex. None needs another, so each is tried. The
/// revoke goes first: it only lowers trust.
pub fn disconnect_codex(dirs: &Dirs) -> anyhow::Result<()> {
    let seat = crate::codex_agents::home().and_then(|home| callers::revoke_seat(dirs, &home));
    let block = crate::codex_agents::disconnect();
    let hooks = remove_codex_hooks();
    let server = remove_codex_server();
    every([seat, block, hooks, server])?;
    println!("Codex no longer runs brain.");
    Ok(())
}

fn remove_codex_server() -> anyhow::Result<()> {
    let removed = process::tool(codex_program()).and_then(|mut codex| {
        codex
            .args(["mcp", "remove", "brain"])
            .stdout(Stdio::null())
            .output()
    });
    let why = match removed {
        Ok(out) if out.status.success() => return Ok(()),
        Ok(out) => format!(
            "{}: {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ),
        Err(e) => e.to_string(),
    };
    anyhow::bail!(
        "codex mcp remove brain failed ({why}), so Codex may still start brain; check codex mcp list"
    )
}

/// The first error of `results`, for the caller to print, after printing the others.
fn every<const N: usize>(results: [anyhow::Result<()>; N]) -> anyhow::Result<()> {
    let mut failed = results.into_iter().filter_map(Result::err);
    let Some(first) = failed.next() else {
        return Ok(());
    };
    for other in failed {
        eprintln!("{}", crate::out::terminal(&format!("brain: {other:#}")));
    }
    Err(first)
}

/// Takes brain's hooks out of `$CODEX_HOME/hooks.json`. A file holding none of them is left
/// alone; one brain cannot read, or that holds them behind a link, is left and is an error.
fn remove_codex_hooks() -> anyhow::Result<()> {
    let home = crate::codex_agents::home()?;
    let file = home.join("hooks.json");
    let unread = || {
        format!(
            "brain cannot read {} as Codex's hooks, so its own may still be in it",
            file.display()
        )
    };
    let text = match std::fs::read_to_string(&file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e).with_context(unread),
    };
    let Some(left) = unmerge_codex_hooks(&text).with_context(unread)? else {
        return Ok(());
    };
    if let Some(link) = [&home, &file].into_iter().find(|path| is_link(path)) {
        anyhow::bail!(
            "{} is a link, so brain left it alone; take brain's hooks out of hooks.json by hand",
            link.display()
        );
    }
    write_atomic(
        &home,
        Path::new("hooks.json"),
        left.as_bytes(),
        Privacy::Normal,
    )
    .with_context(|| format!("writing {}", file.display()))
}

/// Whether `found` runs brain's `hook` for the same point as `ours`, brain being a program named
/// `brain` (or `brain.exe`) wherever it was installed. With `callers` it is the same point
/// whichever caller either carries: a connect with floors on replaces the entry of an earlier one,
/// and a remove takes it either way.
fn is_brains(found: &str, ours: &str, callers: bool) -> bool {
    let split = |c: &str| -> Option<(String, String)> {
        let c = c.trim();
        c.strip_suffix("|| true")
            .unwrap_or(c)
            .trim_end()
            .rsplit_once(" hook ")
            .map(|(program, point)| {
                let program = program.trim_end_matches(['\'', '"']).to_string();
                let point = if callers {
                    uncalled(point)
                } else {
                    point.to_string()
                };
                (program, point)
            })
    };
    match (split(found), split(ours)) {
        (Some((program, a)), Some((_, b))) if a == b => {
            matches!(
                program.rsplit(['/', '\\', ' ', '\'', '"']).next(),
                Some("brain" | "brain.exe")
            )
        }
        _ => false,
    }
}

/// What one tool's own record says of the brain it runs.
enum Found {
    /// No brain there.
    Nothing,
    /// A brain connected with a caller.
    Pinned,
    /// A brain connected with no caller.
    Uncalled,
}

/// `file` as `says` reads it: nothing where there is no file. A file brain cannot read, or cannot
/// parse though it names brain, is an error, never taken for a pinned tool.
fn recorded(file: &Path, says: impl FnOnce(&Value) -> Found) -> Result<Found, ()> {
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Found::Nothing),
        Err(_) => return Err(()),
    };
    match serde_json::from_str(text.trim_start_matches('\u{feff}')) {
        Ok(value) => Ok(says(&value)),
        Err(_) if text.contains("brain") => Err(()),
        Err(_) => Ok(Found::Nothing),
    }
}

/// The line for what `file` says of `tool`; none where it holds no brain without a caller.
/// `command` connects the tool, where there is one that pins it.
fn line(
    tool: &str,
    command: Option<&str>,
    file: &Path,
    says: impl FnOnce(&Value) -> Found,
) -> Option<String> {
    match recorded(file, says) {
        Ok(Found::Nothing | Found::Pinned) => None,
        Ok(Found::Uncalled) => Some(uncalled_line(tool, command)),
        Err(()) => Some(format!(
            "brain cannot read {}, so it cannot say whether {tool} is unpinned",
            file.display()
        )),
    }
}

fn uncalled_line(tool: &str, command: Option<&str>) -> String {
    let run = command.map_or(String::new(), |c| format!("; run `brain connect {c}`"));
    format!("{tool} is unpinned: it reads only what is open{run}")
}

/// `found` for a tool whose record holds what it runs: with `--caller` it is pinned.
fn carries(args: &str) -> Found {
    if args.contains("--caller") {
        Found::Pinned
    } else {
        Found::Uncalled
    }
}

/// Claude Code is judged by what each folder brain knows of has installed, since the shared plugin
/// an earlier release wrote stays for every folder still on it. Those are `~/.claude` and the one
/// this process is told of. Until any Claude Code is a caller, that plugin being there also says
/// one was connected, on whatever folder.
fn claude_unpinned(dirs: &Dirs, home: &Path) -> Vec<String> {
    if !plugin::legacy_written(dirs) {
        return Vec::new();
    }
    let shared = normalise(&plugin::shared_folder(dirs));
    let folders: BTreeSet<PathBuf> = [Some(home.join(".claude")), callers::claude_folder().ok()]
        .into_iter()
        .flatten()
        .collect();
    let mut lines: Vec<String> = folders
        .iter()
        .filter_map(|folder| {
            let file = folder.join("plugins/known_marketplaces.json");
            let said = line("Claude Code", Some("claude-code"), &file, |v| {
                match v["brain"]["installLocation"].as_str() {
                    Some(from) if normalise(Path::new(from)) == shared => Found::Uncalled,
                    Some(_) => Found::Pinned,
                    None => Found::Nothing,
                }
            })?;
            Some(format!("{said} (its folder: {})", folder.display()))
        })
        .collect();
    let pinned = Store::open(&dirs.data)
        .and_then(|store| store.callers())
        .is_ok_and(|rows| rows.iter().any(|r| !r.revoked && r.tool == "claude-code"));
    if lines.is_empty() && !pinned {
        lines.push(uncalled_line("Claude Code", Some("claude-code")));
    }
    lines
}

/// Claude Desktop keeps each extension in a folder of its own, and brain's has no caller to carry
/// yet, so brain's extension being there is an unpinned tool.
fn desktop_unpinned(home: &Path) -> Vec<String> {
    let folder = home.join("Library/Application Support/Claude/Claude Extensions");
    let entries = match std::fs::read_dir(&folder) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(_) => {
            return vec![format!(
                "brain cannot read {}, so it cannot say whether Claude Desktop is unpinned",
                folder.display()
            )];
        }
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let manifest = entry.path().join("manifest.json");
            line("Claude Desktop", None, &manifest, |v| {
                if v["name"] == "brain" && v["author"]["name"] == "omit" {
                    Found::Uncalled
                } else {
                    Found::Nothing
                }
            })
        })
        .collect()
}

/// What `brain status` and `brain floor` say of the tools connected with no caller, which read
/// only what is open, each with the command that pins it.
pub fn unpinned(dirs: &Dirs) -> Vec<String> {
    // While floors are off no tool is pinned, so none is one that was not.
    if !floors_enabled() {
        return Vec::new();
    }
    let Ok(home) = home_folder() else {
        return Vec::new();
    };
    let mut lines = claude_unpinned(dirs, &home);
    // Antigravity runs the copy it installed, not the one brain staged.
    let installed = plugin::agy_installed(&home).join("hooks.json");
    lines.extend(line("Antigravity", Some("antigravity"), &installed, |v| {
        carries(&v.to_string())
    }));
    if let Ok(codex) = crate::codex_agents::home() {
        lines.extend(line(
            "Codex",
            Some("codex"),
            &codex.join("hooks.json"),
            codex_hooks_say,
        ));
    }
    let gemini = home.join(".gemini/settings.json");
    lines.extend(line("Gemini CLI", Some("gemini"), &gemini, |v| {
        v["mcpServers"]["brain"]["args"]
            .as_array()
            .map_or(Found::Nothing, |args| {
                carries(
                    &args
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(" "),
                )
            })
    }));
    lines.extend(desktop_unpinned(&home));
    // A path may hold a line break, which would pass for a line of brain's own.
    lines
        .into_iter()
        .map(|line| line.replace(char::is_control, " "))
        .collect()
}

/// Whether Codex's `hooks.json` holds a brain hook that carries no caller.
fn codex_hooks_say(root: &Value) -> Found {
    root["hooks"]
        .as_object()
        .into_iter()
        .flat_map(|events| events.values())
        .flat_map(|list| list.as_array().into_iter().flatten())
        .flat_map(|entry| entry["hooks"].as_array().into_iter().flatten())
        .filter_map(|hook| hook["command"].as_str())
        .find(|c| c.contains(" hook --door codex") && !c.contains("--caller"))
        .map_or(Found::Nothing, |_| Found::Uncalled)
}

/// `point` without a `--caller <id>`.
fn uncalled(point: &str) -> String {
    let mut words = point.split_whitespace();
    let mut kept = Vec::new();
    while let Some(word) = words.next() {
        if word == "--caller" {
            words.next();
        } else {
            kept.push(word);
        }
    }
    kept.join(" ")
}

/// `brain connect gemini`: as for Codex, in `gemini mcp add`'s own shape. Its scope is the
/// project unless said, its `-e` goes before the name, and it takes no `--`.
pub fn gemini(
    dirs: &Dirs,
    name: Option<&str>,
    indexes: &[PathBuf],
    seat: &Seat,
) -> anyhow::Result<()> {
    let exe = prepare(dirs, name, indexes)?;
    let tool = || {
        Ok(Tool {
            name: "gemini",
            provider: "google",
            config: Some(gemini_config()?),
            sessions: None,
        })
    };
    let caller = pin(dirs, tool, seat, "brain connect gemini")?;
    let registered = register("gemini", &["--scope", "user"], caller.id(), |add| {
        for place in places() {
            add.args(["-e", &place]);
        }
        add.arg("brain").arg(&exe);
        serve(add, "other", name, caller.id());
    })
    .context("running gemini; is Gemini CLI installed and on your PATH?")
    .and_then(|status| {
        anyhow::ensure!(
            status.success(),
            "gemini mcp add failed ({status}); brain is not connected to Gemini CLI now, so run brain connect gemini again"
        );
        Ok(())
    });
    caller.settle(dirs, registered.is_ok())?;
    registered?;
    println!("Gemini CLI can now search your brain; start a new session.");
    Ok(())
}

fn gemini_config() -> anyhow::Result<PathBuf> {
    Ok(home_folder()?.join(".gemini"))
}

/// `brain connect gemini --remove`, offered with floors on: the server out of Gemini CLI, and
/// its seat revoked.
pub fn disconnect_gemini(dirs: &Dirs) -> anyhow::Result<()> {
    let _ = process::tool("gemini").and_then(|mut gemini| {
        gemini
            .args(["mcp", "remove", "--scope", "user", "brain"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
    });
    callers::revoke_seat(dirs, &gemini_config()?)?;
    println!("Gemini CLI no longer runs brain.");
    Ok(())
}

fn antigravity_config() -> anyhow::Result<PathBuf> {
    Ok(home_folder()?.join(".gemini/antigravity-cli"))
}

/// `brain connect antigravity`: the MCP server through `agy mcp add`, and a plugin of hooks and
/// a skill through `agy plugin install`.
pub fn antigravity(
    dirs: &Dirs,
    name: Option<&str>,
    indexes: &[PathBuf],
    seat: &Seat,
) -> anyhow::Result<()> {
    let exe = prepare(dirs, name, indexes)?;
    let home = std::env::home_dir();
    let agy = find_agy(home.as_deref())
        .context("running agy; is Antigravity's agy installed and on your PATH?")?;
    plugin::quotable(&exe)?;
    // An installed brain from before this door prints nothing, which Antigravity cannot parse.
    let probe = Command::new(&exe)
        .args(["hook", "--door", "antigravity", "session-start"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .with_context(|| format!("running {}", exe.display()))?;
    anyhow::ensure!(
        probe.status.success() && probe.stdout.trim_ascii() == b"{}",
        "the installed brain at {} has no Antigravity hooks yet; run brain update first",
        exe.display()
    );
    let tool = || {
        Ok(Tool {
            name: "antigravity",
            provider: "google",
            config: Some(antigravity_config()?),
            sessions: Some(home_folder()?.join(".gemini/antigravity-cli/brain")),
        })
    };
    let caller = pin(dirs, tool, seat, "brain connect antigravity")?;
    let registered = plugin::write_antigravity(dirs, &exe, caller.id()).and_then(|folder| {
        let status = register(&agy, &[], caller.id(), |add| {
            for place in places() {
                add.args(["-e", &place]);
            }
            add.args(["brain", "--"]).arg(&exe);
            serve(add, "antigravity", name, caller.id());
        })
        .context("running agy")?;
        anyhow::ensure!(
            status.success(),
            "agy mcp add failed ({status}); brain is not connected to Antigravity now, so run brain connect antigravity again"
        );
        Ok(folder)
    });
    caller.settle(dirs, registered.is_ok())?;
    let folder = registered?;
    let status = Command::new(&agy)
        .args(["plugin", "install"])
        .arg(folder)
        .status()
        .context("running agy")?;
    anyhow::ensure!(
        status.success(),
        "agy plugin install failed ({status}); Antigravity can search your brain, but the hooks are not connected; run brain connect antigravity again"
    );
    println!("Antigravity can now search your brain; start a new session.");
    Ok(())
}

/// `brain connect antigravity --remove`: the server and the plugin out of Antigravity, and the
/// staged copy out of brain's folder.
pub fn disconnect_antigravity(dirs: &Dirs) -> anyhow::Result<()> {
    if let Some(agy) = find_agy(std::env::home_dir().as_deref()) {
        for args in [["mcp", "remove"], ["plugin", "uninstall"]] {
            let _ = Command::new(&agy)
                .args(args)
                .arg("brain")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
    brain_platform::fs::remove_any(&dirs.data.join(plugin::AGY_FOLDER))?;
    callers::revoke_seat(dirs, &antigravity_config()?)?;
    println!("Antigravity no longer runs brain.");
    Ok(())
}

/// Antigravity's `agy`: the one `BRAIN_AGY` names (so no test runs the real one), else the first
/// on the PATH, else where its installer puts it.
pub(crate) fn find_agy(home: Option<&Path>) -> Option<PathBuf> {
    if let Some(named) = std::env::var_os("BRAIN_AGY") {
        return Some(PathBuf::from(named)).filter(|p| p.is_file());
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let local = home.map(|h| h.join(".local/bin"));
    std::env::split_paths(&path)
        .chain(local)
        .flat_map(|dir| [dir.join("agy"), dir.join("agy.exe")])
        .find(|p| p.is_file())
}

/// Whether Antigravity is on this computer: its `agy`, or a folder one of its apps keeps.
pub(crate) fn antigravity_detected(home: &Path) -> bool {
    find_agy(Some(home)).is_some()
        || [
            ".gemini/antigravity-cli",
            ".gemini/antigravity",
            ".gemini/antigravity-ide",
        ]
        .iter()
        .any(|d| home.join(d).is_dir())
}

/// What every connect does before it runs the tool: the name is checked, the install is found
/// and the folders named are kept.
fn prepare(dirs: &Dirs, name: Option<&str>, indexes: &[PathBuf]) -> anyhow::Result<PathBuf> {
    if let Some(n) = name {
        crate::room::check_name(n)?;
    }
    let exe = installed(dirs)?;
    if !indexes.is_empty() {
        show_at_start(dirs, indexes)?;
    }
    Ok(exe)
}

/// The variables that say where the brain is, as `NAME=value`: Codex and Gemini CLI start a
/// server with only a few of the caller's, so these go into the entry.
fn places() -> Vec<String> {
    ["BRAIN_HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME", "APPDATA"]
        .iter()
        .filter_map(|name| Some(format!("{name}={}", std::env::var(name).ok()?)))
        .collect()
}

/// `<program> mcp remove` then `<program> mcp add`, so a second connect replaces the first. The
/// remove's result is ignored: a first connect has nothing to remove. `entry` writes what
/// follows the scope of the add, the server's name first or after the tool's own flags. Some tools
/// say the command line they were given, which a model running this would read, so what the add
/// says is shown with `secret` (the id it was given) left out.
fn register(
    program: impl AsRef<std::ffi::OsStr>,
    scope: &[&str],
    secret: Option<&str>,
    entry: impl FnOnce(&mut Command),
) -> std::io::Result<ExitStatus> {
    let mcp = |verb| {
        process::tool(program.as_ref()).map(|mut command| {
            command.args(["mcp", verb]).args(scope);
            command
        })
    };
    let _ = mcp("remove")?
        .arg("brain")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let mut add = mcp("add")?;
    entry(&mut add);
    // With no id there is nothing to leave out, and the tool speaks for itself.
    let Some(id) = secret else {
        return add.status();
    };
    let out = add.stdin(Stdio::null()).output()?;
    print!(
        "{}",
        String::from_utf8_lossy(&out.stdout).replace(id, "<id>")
    );
    eprint!(
        "{}",
        String::from_utf8_lossy(&out.stderr).replace(id, "<id>")
    );
    Ok(out.status)
}

/// The arguments the installed brain serves with.
fn serve(command: &mut Command, door: &str, name: Option<&str>, caller: Option<&str>) {
    command.args(["mcp", "--door", door]);
    if let Some(id) = caller {
        command.args(["--caller", id]);
    }
    command
        // One word, so a name starting with `-` is never read as a flag.
        .args(name.map(|n| format!("--as={n}")));
}

/// Names the memory folders every session starts with.
fn show_at_start(dirs: &Dirs, indexes: &[PathBuf]) -> anyhow::Result<()> {
    let indexes: Vec<PathBuf> = indexes
        .iter()
        .map(|folder| {
            let found = folder.canonicalize().ok().filter(|f| f.is_dir());
            found.with_context(|| format!("--index {}: no such folder", folder.display()))
        })
        .collect::<anyhow::Result<_>>()?;
    Config::edit(dirs, |config| config.session.indexes = indexes)?;
    Ok(())
}

/// The plugin, through Claude Code's own `plugin` command, replacing one added before.
fn hooks(dirs: &Dirs, exe: &Path, caller: Option<&str>) -> anyhow::Result<()> {
    plugin::quotable(exe)?;
    knows_hooks(exe)?;
    let folder = plugin::write(dirs, exe, caller)?;
    let tool = || process::tool("claude").context("running claude");
    let _ = tool()?
        .args(["plugin", "marketplace", "remove", "brain"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let add = ["plugin", "marketplace", "add"];
    claude(tool()?.args(add).arg(folder))?;
    claude(tool()?.args(["plugin", "install", "brain@brain"]))
}

/// An installed brain from before `hook` exits 2 on it, which blocks every prompt.
fn knows_hooks(exe: &Path) -> anyhow::Result<()> {
    let knows = Command::new(exe)
        .args(["hook", "session-start"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .with_context(|| format!("running {}", exe.display()))?;
    anyhow::ensure!(
        knows.success(),
        "the installed brain at {} has no hooks yet; run brain update first",
        exe.display()
    );
    Ok(())
}

fn claude(command: &mut Command) -> anyhow::Result<()> {
    let status = command.status().context("running claude")?;
    anyhow::ensure!(status.success(), "claude plugin failed ({status})");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{hook_command, is_brains, merge_codex_hooks, unmerge_codex_hooks};

    #[test]
    fn removing_takes_brains_hooks_whichever_caller_they_carry() {
        let start = hook_command("/opt/brain", "session-start", false, Some("c1"));
        let prompt = hook_command("/opt/brain", "prompt", false, Some("c1"));
        let file = merge_codex_hooks(None, &start, &prompt, true).unwrap();
        let left = unmerge_codex_hooks(&file).unwrap().unwrap();
        assert!(!left.contains(" hook "), "{left}");
    }

    #[test]
    fn windows_codex_runs_the_quoted_path_with_the_call_operator() {
        assert_eq!(
            hook_command(r"C:\Program Files\brain\brain.exe", "prompt", true, None),
            r"& 'C:\Program Files\brain\brain.exe' hook --door codex prompt"
        );
        assert_eq!(
            hook_command("/opt/brain", "prompt", false, None),
            "'/opt/brain' hook --door codex prompt || true"
        );
    }

    #[test]
    fn a_command_with_the_call_operator_is_brains_only_when_it_runs_brain_for_the_same_point() {
        let ours = hook_command(r"C:\b\brain.exe", "prompt", true, None);
        for mine in [
            r#"& "C:\old place\brain.exe" hook --door codex prompt"#,
            r#""C:\old place\brain.exe" hook --door codex prompt"#,
            r"& C:\old\brain.exe hook --door codex prompt",
        ] {
            assert!(is_brains(mine, &ours, true), "{mine}");
        }
        for theirs in [
            r#"& "C:\tools\other.exe" hook --door codex prompt"#,
            r#"& "C:\b\brain.exe" hook --door codex session-start"#,
            r#"& "C:\b\brain.exe" hook --door codex prompt --verbose"#,
            r#"& "C:\b\brain.exe" hook prompt"#,
        ] {
            assert!(!is_brains(theirs, &ours, true), "{theirs}");
        }
    }

    #[test]
    fn a_hook_for_one_caller_is_replaced_by_the_same_point_for_another_or_for_none() {
        let id = |c: char| c.to_string().repeat(32);
        let mine = |caller: Option<&str>| hook_command("/opt/brain", "prompt", false, caller);
        let start = hook_command("/opt/brain", "session-start", false, None);
        let (first, second) = (id('a'), id('b'));
        // An unpinned entry, then the same point pinned, then pinned to another.
        let mut file = merge_codex_hooks(None, &start, &mine(None), true).unwrap();
        file = merge_codex_hooks(Some(&file), &start, &mine(Some(&first)), true).unwrap();
        // Two entries, session start and prompt: the pinned prompt took the unpinned one's place.
        assert_eq!(file.matches("hook --door codex").count(), 2, "{file}");
        assert!(
            !file.contains("codex prompt"),
            "the unpinned entry stayed: {file}"
        );
        file = merge_codex_hooks(Some(&file), &start, &mine(Some(&second)), true).unwrap();
        assert!(file.contains(&second) && !file.contains(&first), "{file}");
        assert_eq!(file.matches("codex --caller").count(), 1, "{file}");
        assert!(is_brains(&mine(Some(&first)), &mine(None), true));
        assert!(!is_brains(&mine(Some(&first)), &start, true));
    }

    #[test]
    fn the_older_windows_form_is_replaced_by_the_new_one_and_the_persons_hook_stays() {
        let old = r#"{"hooks": {"UserPromptSubmit": [
            {"hooks": [{"type": "command", "command": "\"C:\\old place\\brain.exe\" hook --door codex prompt"}]},
            {"hooks": [{"type": "command", "command": "& \"C:\\tools\\other.exe\" hook --door codex prompt"}]}]}}"#;
        let start = hook_command(r"C:\b\brain.exe", "session-start", true, None);
        let prompt = hook_command(r"C:\b\brain.exe", "prompt", true, None);
        let merged = merge_codex_hooks(Some(old), &start, &prompt, true).unwrap();
        assert!(!merged.contains("old place"), "{merged}");
        assert!(merged.contains("other.exe"), "{merged}");
        assert_eq!(
            merged.matches("hook --door codex prompt").count(),
            2,
            "{merged}"
        );
    }
}
