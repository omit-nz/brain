//! `brain connect`: registers the installed brain as an AI tool's MCP server, and for Claude Code
//! its hooks as a plugin, through that tool's own commands, so brain never edits another app's
//! settings. The two files it writes in another app's folder are Codex's: a marked block in
//! AGENTS.md, and brain's own entries in `hooks.json`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};

use anyhow::Context;
use brain::update;
use brain_index::callers::{CallerRow, NewCaller, seat_key};
use brain_index::store::{Store, Updating};
use brain_note::floor::{Tier, floors_enabled};
use brain_note::norm::normalise;
use brain_platform::clock::{Clock, SystemClock};
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Privacy, create_dir_private, is_folder, is_link, remove, write_atomic};
use brain_platform::{process, service};
use serde_json::Value;

use crate::callers;
use crate::config::Config;
use crate::plugin;
use crate::setup::resolved;

/// The plugin's id in Claude Code, which `hooks` installs, the guard's status looks for and an
/// uninstall takes out.
pub(crate) const PLUGIN: &str = "brain@brain";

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

/// The `codex` on `PATH`, else the one the ChatGPT desktop app carries, so the app alone is
/// enough to connect it.
pub(crate) fn codex_program() -> PathBuf {
    // `BRAIN_APPLICATIONS` stands in for the system's folder, so no test finds an installed app.
    let system = std::env::var_os("BRAIN_APPLICATIONS")
        .map_or_else(|| PathBuf::from("/Applications"), PathBuf::from);
    let on_path = std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join("codex").is_file()));
    std::env::home_dir()
        .map(|home| home.join("Applications"))
        .into_iter()
        .chain([system])
        .map(|apps| apps.join("ChatGPT.app/Contents/Resources/codex-cli/bin/codex"))
        .find(|codex| !on_path && codex.is_file())
        .unwrap_or_else(|| "codex".into())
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
        for place in places() {
            add.args(["--env", &place]);
        }
        // Codex starts a server with few of its variables, and an id is good only on the folder
        // the server is told it runs on.
        if let Some(home) = caller.id().and(std::env::var("CODEX_HOME").ok())
            && !home.is_empty()
        {
            add.args(["--env", &format!("CODEX_HOME={home}")]);
        }
        add.arg("--").arg(&exe);
        serve(add, "other", name, caller.id());
        // The ChatGPT side of OpenAI's desktop app shares this entry and drops its variables.
        if let Ok(home) = std::env::var("BRAIN_HOME") {
            add.args(["--home", &home]);
        }
    })
    .context("running codex; is Codex or the ChatGPT app installed?")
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

/// Brain's hooks in `$CODEX_HOME/hooks.json`, the rest of the file as it was. Codex has no command
/// to add one, and skips a hook until the person trusts it in `/hooks`. A file brain cannot read
/// as Codex's hooks is left alone, and said.
fn codex_hooks(exe: &Path, caller: Option<&str>) -> anyhow::Result<()> {
    // A hook an app starts has none of the shell's variables, so it names the folder too. Last, so
    // that `is_brains` can set it aside.
    let home = std::env::var("BRAIN_HOME")
        .ok()
        .filter(|home| !home.is_empty());
    let home = match &home {
        Some(home) => format!(" --home '{}'", plugin::quotable(Path::new(home))?),
        None => String::new(),
    };
    let command = |point: &str| -> anyhow::Result<String> {
        let path = plugin::quotable(exe)?;
        Ok(hook_command(
            path,
            &format!("{point}{home}"),
            std::env::consts::FAMILY == "windows",
            caller,
        ))
    };
    let (start, prompt) = (command("session-start")?, command("prompt")?);
    knows_hooks(exe)?;
    let home = crate::codex_agents::home()?;
    let file = home.join("hooks.json");
    let alone = |what: &Path, why: &str| {
        eprintln!(
            "{} {why}, so brain left it alone and Codex runs none of brain's hooks.",
            what.display()
        );
        Ok(())
    };
    for link in [&home, &file] {
        if is_link(link) {
            return alone(link, "is a link");
        }
    }
    let kept = match std::fs::read_to_string(&file) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => return alone(&file, "cannot be read as text"),
    };
    let Some(merged) = merge_codex_hooks(kept.as_deref(), &start, &prompt, floors_enabled()) else {
        return alone(&file, "is not a hooks file brain can read");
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
    .with_context(|| format!("writing {}", file.display()))?;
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
        drop_hooks(list, |c| is_brains(c, command, callers));
        let mut ours = json!({"hooks": [{"type": "command", "command": command, "timeout": 5}]});
        if let Some(matcher) = matcher {
            ours["matcher"] = json!(matcher);
        }
        list.push(ours);
    }
    serde_json::to_string_pretty(&root).ok().map(|t| t + "\n")
}

/// `list` without the hooks whose command is `ours`. A hook of the person's that shares
/// an entry with brain's stays in it; an entry brain emptied goes, one that was empty already stays.
fn drop_hooks(list: &mut Vec<serde_json::Value>, ours: impl Fn(&str) -> bool) {
    use serde_json::Value;
    list.retain_mut(|entry| {
        let Some(inner) = entry.get_mut("hooks").and_then(Value::as_array_mut) else {
            return true;
        };
        let before = inner.len();
        inner.retain(|h| !h.get("command").and_then(Value::as_str).is_some_and(&ours));
        inner.len() == before || !inner.is_empty()
    });
}

/// `existing` without brain's two hooks, or with `exe` only those that run it, an event they leave
/// empty going too; `None` when it holds neither, and an error when it is not a hooks file, so
/// brain cannot tell.
fn unmerge_codex_hooks(existing: &str, exe: Option<&Path>) -> anyhow::Result<Option<String>> {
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
        let any = hook_command("brain", point, false, None);
        drop_hooks(list, |c| {
            is_brains(c, &any, true) && exe.is_none_or(|exe| runs(c, exe))
        });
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
    let block = crate::codex_agents::home().and_then(|home| crate::codex_agents::disconnect(&home));
    let hooks = crate::codex_agents::home()
        .and_then(|home| remove_codex_hooks(&home, None))
        .map(drop);
    let server = remove_codex_server();
    every([seat, block, hooks, server])?;
    println!("Codex no longer runs brain.");
    Ok(())
}

fn remove_codex_server() -> anyhow::Result<()> {
    let why = match process::tool(codex_program())
        .args(["mcp", "remove", "brain"])
        .stdout(Stdio::null())
        .output()
    {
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

/// What is left of a `hooks.json` brain made once its own hooks are out.
const NO_HOOKS: &str = "{\n  \"hooks\": {}\n}\n";

/// Takes brain's hooks out of the `hooks.json` in Codex's folder `home`, or with `exe` only those that run it, and
/// says whether it held any. A file holding none of them is left alone; one brain cannot read, or
/// that holds them behind a link, is left and is an error.
pub(crate) fn remove_codex_hooks(home: &Path, exe: Option<&Path>) -> anyhow::Result<bool> {
    let file = home.join("hooks.json");
    let unread = || {
        format!(
            "brain cannot read {} as Codex's hooks, so its own may still be in it",
            file.display()
        )
    };
    let text = match std::fs::read_to_string(&file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e).with_context(unread),
    };
    let Some(left) = unmerge_codex_hooks(&text, exe).with_context(unread)? else {
        return Ok(false);
    };
    if let Some(link) = [home, &file].into_iter().find(|path| is_link(path)) {
        anyhow::bail!(
            "{} is a link, so brain left it alone; take brain's hooks out of hooks.json by hand",
            link.display()
        );
    }
    // Uninstalling takes the file too when it holds no more than what brain writes into a new one.
    if exe.is_some() && left == NO_HOOKS {
        remove(&file).with_context(|| format!("removing {}", file.display()))?;
        return Ok(true);
    }
    write_atomic(
        home,
        Path::new("hooks.json"),
        left.as_bytes(),
        Privacy::Normal,
    )
    .with_context(|| format!("writing {}", file.display()))?;
    Ok(true)
}

/// Whether the `hooks.json` in Codex's folder `home` holds brain's hooks, whichever brain they run,
/// or with `exe` any that run it.
pub(crate) fn has_codex_hooks(home: &Path, exe: Option<&Path>) -> anyhow::Result<bool> {
    match std::fs::read_to_string(home.join("hooks.json")) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        text => Ok(unmerge_codex_hooks(&text?, exe)?.is_some()),
    }
}

/// Whether the hook command `found` runs `exe`. brain writes it in single quotes; a person who
/// edits it may use double ones or none, and may put a quoted word of their own before it.
pub(crate) fn runs(found: &str, exe: &Path) -> bool {
    found.match_indices(" hook ").any(|(at, _)| {
        last_word(&found[..at])
            .is_some_and(|program| resolved(Path::new(&program)) == resolved(exe))
    })
}

/// The last word of `text` as a POSIX shell reads it; `None` where a quote is left open.
fn last_word(text: &str) -> Option<String> {
    let (mut word, mut ended) = (String::new(), false);
    let mut quote = None;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quote.is_none() && c.is_whitespace() {
            ended = true;
            continue;
        }
        if std::mem::take(&mut ended) {
            word.clear();
        }
        match (quote, c) {
            (Some(open), c) if c == open => quote = None,
            (None, '\'' | '"') => quote = Some(c),
            (None, '\\') => word.extend(chars.next()),
            (Some('"'), '\\') if matches!(chars.peek(), Some('"' | '\\' | '$' | '`')) => {
                word.extend(chars.next());
            }
            _ => word.push(c),
        }
    }
    quote.is_none().then_some(word)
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
                let point = point.split(" --home ").next().unwrap_or(point);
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
#[derive(Clone, Copy, Default, PartialEq)]
enum Found {
    /// No brain there.
    #[default]
    Nothing,
    /// A brain connected with a caller.
    Pinned,
    /// A brain connected with no caller.
    Uncalled,
}

/// `file`, as JSON or by its name TOML, as `says` reads it: nothing where there is no file. A file
/// brain cannot read, or cannot parse though it names brain, is an error, never taken for a pinned
/// tool.
fn recorded<T: Default>(file: &Path, says: impl FnOnce(&Value) -> T) -> Result<T, ()> {
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(T::default()),
        Err(_) => return Err(()),
    };
    let body = text.trim_start_matches('\u{feff}');
    let value: Option<Value> = if file.extension().is_some_and(|e| e == "toml") {
        toml::from_str(body).ok()
    } else {
        serde_json::from_str(body).ok()
    };
    match value {
        Some(value) => Ok(says(&value)),
        None if text.contains("brain") => Err(()),
        None => Ok(T::default()),
    }
}

/// What an app's records say together: the first that holds brain, and else that one could not be
/// read, which matters only while no other holds it.
fn any_record(records: impl IntoIterator<Item = Result<Found, ()>>) -> Result<Found, ()> {
    let mut said = Ok(Found::Nothing);
    for record in records {
        match record {
            Ok(Found::Nothing) => {}
            Ok(found) => return Ok(found),
            Err(()) => said = Err(()),
        }
    }
    said
}

/// Whether a table of MCP servers holds brain's.
fn server_says(servers: &Value) -> Found {
    if servers["brain"].is_object() {
        Found::Uncalled
    } else {
        Found::Nothing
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

/// Claude Desktop keeps each extension in a folder of its own.
fn desktop_extensions(home: &Path) -> PathBuf {
    home.join("Library/Application Support/Claude/Claude Extensions")
}

/// Each extension's manifest, or an error where the folder of them cannot be read.
fn desktop_manifests(home: &Path) -> Result<Vec<PathBuf>, ()> {
    match std::fs::read_dir(desktop_extensions(home)) {
        Ok(entries) => Ok(entries
            .flatten()
            // A stray file such as `.DS_Store` is no extension, and reading in it would fail.
            .filter(|entry| entry.path().is_dir())
            .map(|entry| entry.path().join("manifest.json"))
            .collect()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(_) => Err(()),
    }
}

/// brain's extension has no caller to carry yet, so it being there is an unpinned tool.
fn desktop_says(manifest: &Value) -> Found {
    if manifest["name"] == "brain" && manifest["author"]["name"] == "omit" {
        Found::Uncalled
    } else {
        Found::Nothing
    }
}

fn desktop_unpinned(home: &Path) -> Vec<String> {
    match desktop_manifests(home) {
        Ok(manifests) => manifests
            .iter()
            .filter_map(|manifest| line("Claude Desktop", None, manifest, desktop_says))
            .collect(),
        Err(()) => vec![format!(
            "brain cannot read {}, so it cannot say whether Claude Desktop is unpinned",
            desktop_extensions(home).display()
        )],
    }
}

/// Where each tool that only reads through brain's server, or runs hooks that do not guard,
/// records it.
pub(crate) fn antigravity_hooks(home: &Path) -> PathBuf {
    // Antigravity runs the copy it installed, not the one brain staged.
    plugin::agy_installed(home).join("hooks.json")
}

/// Where `agy mcp add` writes the servers Antigravity runs.
pub(crate) fn antigravity_servers(home: &Path) -> PathBuf {
    home.join(".gemini/config/mcp_config.json")
}

/// Where `gemini mcp add` writes the servers Gemini CLI runs.
pub(crate) fn gemini_settings(home: &Path) -> PathBuf {
    home.join(".gemini/settings.json")
}

fn antigravity_says(hooks: &Value) -> Found {
    carries(&hooks.to_string())
}

fn gemini_says(settings: &Value) -> Found {
    let servers = &settings["mcpServers"];
    match servers["brain"]["args"].as_array() {
        Some(args) => carries(
            &args
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" "),
        ),
        // A server with no arguments carries no caller.
        None => server_says(servers),
    }
}

/// Where a connected app stands on a pasted secret.
#[derive(Clone, Copy)]
enum Guard {
    Stops,
    No,
    CannotTell,
}

impl Guard {
    fn line(self, app: &str) -> String {
        match self {
            Guard::Stops => format!("{app}: pasted secrets are stopped before they are sent"),
            Guard::No => format!("{app}: pasted secrets are not guarded"),
            Guard::CannotTell => {
                format!("{app}: brain cannot tell whether pasted secrets are guarded")
            }
        }
    }
}

/// Whether the Claude Code on `folder` has brain at all, its plugin or a server in one of
/// `servers`, and whether its own settings show the plugin, whose hook is the guard, installed for
/// the person and switched on.
fn claude_folder_guard(folder: &Path, servers: &[PathBuf]) -> Option<Guard> {
    let market = recorded(&folder.join("plugins/known_marketplaces.json"), |v| {
        !v["brain"].is_null()
    });
    let settings = recorded(&folder.join("settings.json"), |v| {
        let on = v["enabledPlugins"][PLUGIN].as_bool();
        (on, v["disableAllHooks"] == true)
    });
    let installed = recorded(&folder.join("plugins/installed_plugins.json"), |v| {
        v["plugins"][PLUGIN]
            .as_array()
            .map(|all| all.iter().any(|p| p["scope"] == "user"))
    });
    let server = any_record(
        servers
            .iter()
            .map(|file| recorded(file, |v| server_says(&v["mcpServers"]))),
    );
    let has_brain = market != Ok(false)
        || settings.map_or(true, |(on, _)| on.is_some())
        || installed.map_or(true, |user| user.is_some())
        || server != Ok(Found::Nothing);
    if !has_brain {
        return None;
    }
    // With the marketplace or the server record unread, a folder whose other records do not
    // hold brain may or may not have it.
    let read =
        market == Ok(true) || (market.is_ok() && server.is_ok()) || server == Ok(Found::Uncalled);
    Some(match (settings, installed) {
        // A hook that is switched off stops nothing, whatever else cannot be read.
        (Ok((Some(false), _)), _) => Guard::No,
        (Ok((on, true)), user) if read || on.is_some() || matches!(user, Ok(Some(_))) => Guard::No,
        (Ok((Some(true), false)), Ok(Some(true))) => Guard::Stops,
        (Ok((on, _)), Ok(user)) if read || on.is_some() || user.is_some() => Guard::No,
        _ => Guard::CannotTell,
    })
}

/// Claude Code's lines: one for each config folder that has brain, told apart by their folders
/// where there is more than one.
fn claude_guarded(dirs: &Dirs, home: &Path, rows: &[CallerRow]) -> Vec<String> {
    let called: Vec<&CallerRow> = rows.iter().filter(|r| r.tool == "claude-code").collect();
    // Keyed so that one folder written two ways is one line.
    let folders: BTreeMap<String, PathBuf> =
        [Some(home.join(".claude")), callers::claude_folder().ok()]
            .into_iter()
            .flatten()
            .chain(
                called
                    .iter()
                    .filter_map(|r| r.config_dir.as_ref().map(PathBuf::from)),
            )
            .map(|folder| (seat_key(&folder), folder))
            .collect();
    let mut found: Vec<(&PathBuf, Guard)> = folders
        .values()
        .filter_map(|folder| {
            // A connect registers the server for the person: inside the folder
            // `CLAUDE_CONFIG_DIR` names, and beside `~/.claude` where it names none.
            let mut servers = vec![folder.join(".claude.json")];
            if seat_key(folder) == seat_key(&home.join(".claude")) {
                servers.push(home.join(".claude.json"));
            }
            let here = claude_folder_guard(folder, &servers).or_else(|| {
                called
                    .iter()
                    .any(|r| r.sits_on(folder))
                    .then_some(Guard::No)
            })?;
            Some((folder, here))
        })
        .collect();
    let default = home.join(".claude");
    if found.is_empty() && (!called.is_empty() || plugin::written(dirs)) {
        found.push((&default, Guard::No));
    }
    let alone = found.len() == 1;
    found
        .into_iter()
        .map(|(folder, guard)| {
            let line = guard.line("Claude Code");
            if alone {
                line
            } else {
                format!("{line} (its folder: {})", folder.display())
            }
        })
        .collect()
}

/// What `brain status` says of each connected app and pasted secrets. Only Claude Code has a
/// hook that stops one.
pub fn guarded_lines(dirs: &Dirs) -> Vec<String> {
    let Ok(home) = home_folder() else {
        return Vec::new();
    };
    // A store that cannot be read holds no callers here; the apps' own records still count.
    let mut rows = Store::open(&dirs.data)
        .and_then(|store| store.callers())
        .unwrap_or_default();
    rows.retain(|row| !row.revoked);
    let mut lines = claude_guarded(dirs, &home, &rows);
    // A connect keeps brain's server where its hooks cannot be added, so each is looked for.
    let codex = crate::codex_agents::home().ok().map(|codex| {
        any_record([
            recorded(&codex.join("hooks.json"), codex_hooks_say),
            recorded(&codex.join("config.toml"), |v| {
                server_says(&v["mcp_servers"])
            }),
        ])
    });
    let antigravity = any_record([
        recorded(&antigravity_hooks(&home), antigravity_says),
        recorded(&antigravity_servers(&home), |v| {
            server_says(&v["mcpServers"])
        }),
    ]);
    let desktop = desktop_manifests(&home).and_then(|manifests| {
        any_record(
            manifests
                .iter()
                .map(|manifest| recorded(manifest, desktop_says)),
        )
    });
    let others = [
        ("Codex", "codex", codex),
        (
            "Gemini CLI",
            "gemini",
            Some(recorded(&gemini_settings(&home), |v| {
                server_says(&v["mcpServers"])
            })),
        ),
        ("Antigravity", "antigravity", Some(antigravity)),
        ("Claude Desktop", "claude-desktop", Some(desktop)),
    ];
    for (app, tool, says) in others {
        let guard = match says {
            _ if rows.iter().any(|r| r.tool == tool) => Guard::No,
            Some(Ok(Found::Nothing)) | None => continue,
            Some(Ok(_)) => Guard::No,
            Some(Err(())) => Guard::CannotTell,
        };
        lines.push(guard.line(app));
    }
    // A path may hold a line break, which would pass for a line of brain's own.
    lines
        .into_iter()
        .map(|line| line.replace(char::is_control, " "))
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
    lines.extend(line(
        "Antigravity",
        Some("antigravity"),
        &antigravity_hooks(&home),
        antigravity_says,
    ));
    if let Ok(codex) = crate::codex_agents::home() {
        lines.extend(line(
            "Codex",
            Some("codex"),
            &codex.join("hooks.json"),
            codex_hooks_say,
        ));
    }
    lines.extend(line(
        "Gemini CLI",
        Some("gemini"),
        &gemini_settings(&home),
        gemini_says,
    ));
    lines.extend(desktop_unpinned(&home));
    // A path may hold a line break, which would pass for a line of brain's own.
    lines
        .into_iter()
        .map(|line| line.replace(char::is_control, " "))
        .collect()
}

/// What Codex's `hooks.json` holds of brain: uncalled when any of its hooks carries no caller.
fn codex_hooks_say(root: &Value) -> Found {
    let brains: Vec<&str> = root["hooks"]
        .as_object()
        .into_iter()
        .flat_map(|events| events.values())
        .flat_map(|list| list.as_array().into_iter().flatten())
        .flat_map(|entry| entry["hooks"].as_array().into_iter().flatten())
        .filter_map(|hook| hook["command"].as_str())
        .filter(|c| c.contains(" hook --door codex"))
        .collect();
    if brains.is_empty() {
        Found::Nothing
    } else if brains.iter().any(|c| !c.contains("--caller")) {
        Found::Uncalled
    } else {
        Found::Pinned
    }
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
    let _ = process::tool("gemini")
        .args(["mcp", "remove", "--scope", "user", "brain"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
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
        let mut command = process::tool(program.as_ref());
        command.args(["mcp", verb]).args(scope);
        command
    };
    let _ = mcp("remove")
        .arg("brain")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let mut add = mcp("add");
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
    let _ = process::tool("claude")
        .args(["plugin", "marketplace", "remove", "brain"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let add = ["plugin", "marketplace", "add"];
    claude(process::tool("claude").args(add).arg(folder))?;
    claude(process::tool("claude").args(["plugin", "install", PLUGIN]))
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
    use super::{hook_command, is_brains, merge_codex_hooks, runs, unmerge_codex_hooks};

    #[test]
    fn a_hook_runs_brain_however_its_path_is_quoted() {
        let exe = std::path::Path::new("/a b/brain");
        for ours in [
            "'/a b/brain' hook --door codex prompt || true",
            "\"/a b/brain\" hook --door codex prompt",
            r"/a\ b/brain hook --door codex prompt",
            r#"/"a b"/brain hook --door codex prompt"#,
            "MINE='x hook y' \"/a b/brain\" hook prompt",
        ] {
            assert!(runs(ours, exe), "{ours}");
        }
        for theirs in [
            "'/another/brain' hook --door codex prompt",
            "\"/another/brain\" hook --door codex prompt",
            "/a b/brain hook --door codex prompt",
            "'/a b/brain' mine hook prompt",
            "'/a b/brain hook prompt",
            "brain hook prompt",
        ] {
            assert!(!runs(theirs, exe), "{theirs}");
        }
    }

    #[test]
    fn removing_takes_brains_hooks_whichever_caller_they_carry() {
        let start = hook_command("/opt/brain", "session-start", false, Some("c1"));
        let prompt = hook_command("/opt/brain", "prompt", false, Some("c1"));
        let file = merge_codex_hooks(None, &start, &prompt, true).unwrap();
        let left = unmerge_codex_hooks(&file, None).unwrap().unwrap();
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
