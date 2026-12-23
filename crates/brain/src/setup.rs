//! `brain setup`: what it takes, what it asks, and the order it writes in. The config is written
//! last, so whoever finds it finds the folder and the index in place.

use std::io::{IsTerminal, Write};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, bail, ensure};
use brain_index::store::{Store, Updating};
use brain_index::vaults::{Doubt, Recognised};
use brain_note::{Entry, Layout, Note, Vault, mark};
use brain_platform::account;
use brain_platform::clock::Clock;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Lock, create_dir_private, is_link};

use crate::cli::{self, Switch};
use crate::config::{Config, REVIEW_RANGE, review_range};
use crate::connect::{self, CodexEntry};
use crate::daemon::writer_lock;
use crate::import::{self, guided};
use crate::offer;
use crate::out::terminal;
use crate::plugin;
use crate::room;
use crate::sessions::{self, Choices, DAYS};
use crate::usage;

#[derive(clap::Args, Default, PartialEq)]
pub struct SetupArgs {
    /// Take the defaults and ask nothing. A bare `brain setup` does the same, then, in a terminal,
    /// the guided import.
    #[arg(long, conflicts_with = "guided")]
    auto: bool,
    /// Be asked each choice.
    #[arg(long)]
    guided: bool,
    /// Your name, as brain writes it on your notes.
    #[arg(long)]
    me: Option<String>,
    /// The folder for your notes, as a full path.
    #[arg(long)]
    vault: Option<PathBuf>,
    /// Keep copies of Claude Code's auto-memory.
    #[arg(long, value_enum)]
    memory: Option<Switch>,
    /// Send the day's usage counts to omit.
    #[arg(long, value_enum)]
    usage: Option<Switch>,
    /// Read past Claude Code, Codex and Antigravity sessions.
    #[arg(long, value_enum)]
    sessions: Option<Switch>,
    /// Read what a session's agents said too.
    #[arg(long, value_enum)]
    agent_sessions: Option<Switch>,
    /// A folder whose sessions are never read (repeatable).
    #[arg(long)]
    leave_out: Vec<PathBuf>,
    /// How many days of sessions to keep (7 to 365).
    #[arg(long)]
    session_days: Option<u16>,
    #[arg(
        long,
        help = format!("How many days until a note is checked again ({})", review_range()),
        value_parser = clap::value_parser!(u16)
            .range(i64::from(*REVIEW_RANGE.start())..=i64::from(*REVIEW_RANGE.end()))
    )]
    review_days: Option<u16>,
    /// Connect Antigravity to brain, replacing its `brain` MCP entry.
    #[arg(long, value_enum)]
    connect_antigravity: Option<Switch>,
}

pub fn run(dirs: &Dirs, clock: &dyn Clock, args: SetupArgs) -> anyhow::Result<()> {
    let guided = args.guided && !args.auto;
    let bare = args == SetupArgs::default();
    // An unreadable config stops here, before anything is asked or written.
    let before = Config::find(dirs)?;
    let home = std::env::home_dir().context("this computer names no home folder")?;
    let projects = sessions::projects()?;
    let sources = sessions::sources()?;

    let held = before.as_ref().map(|c| c.me.clone());
    let mut found = None;
    let given = match args.me.map(|me| me.trim().to_string()) {
        Some(me) if !me.is_empty() => Some(me),
        _ if guided => {
            let kept = held.clone().or_else(|| {
                found = account::name();
                found.clone()
            });
            ask("Your name", kept.as_deref().unwrap_or(""))?.filter(|a| !a.is_empty())
        }
        _ => None,
    };
    if let Some(me) = &given {
        room::check_name(me)?;
    }
    let me_given = given.is_some();
    let me = name(given, held, || found.or_else(account::name))?;

    let configured = before.as_ref().map(|c| c.vault.clone());
    let given = match args.vault {
        Some(vault) => Some(vault),
        None if guided => {
            let kept = configured.clone().or_else(|| default_folder(&home).ok());
            let kept = kept.map(|p| p.display().to_string()).unwrap_or_default();
            ask("Folder for your notes", &kept)?
                .filter(|a| !a.is_empty())
                .map(PathBuf::from)
        }
        None => None,
    };
    let vault_given = given.is_some();
    let root = notes_folder(&home, given, configured.clone())?;
    let recorded = take_folder(dirs, &root, true, configured.as_deref())?;

    let followed = before.as_ref().is_some_and(|c| c.memory.projects.is_some());
    let said_no = before.as_ref().is_some_and(|c| c.memory.off);
    let memory_folder = followable(&projects);
    // What an unanswered question comes to: what is followed stays, else follow where nothing
    // speaks against it. A copied memory with nothing followed cannot be told from an unfollow.
    // A broken record never blocks saying no: it is not read once the person has answered, and
    // guided setup still asks over it, offering off.
    let unsettled = args.memory.is_none() && !followed && !said_no && memory_folder.is_some();
    let copied = match unsettled.then(|| import::memory_was_copied(dirs)) {
        Some(Err(e)) if guided => {
            eprintln!("{}", terminal(&format!("brain: {e:#}")));
            true
        }
        read => read.transpose()?.unwrap_or(false),
    };
    let follows_unasked = args.memory.is_none() && (followed || (unsettled && !copied));
    let memory = match args.memory {
        // Enter on a shown `off` is the person taking it, so it is recorded as their no.
        None if guided => ask_switch(
            "Keep copies of Claude Code's auto-memory?",
            follows_unasked,
            (!follows_unasked).then_some(Switch::Off),
        )?,
        memory => memory,
    };
    let sending = before.as_ref().is_none_or(|c| c.usage.send);
    let send = match args.usage {
        None if guided => ask_switch("Send the day's usage counts to omit?", sending, None)?,
        send => send,
    };
    let past = Choices {
        switch: args.sessions,
        days: args.session_days,
        leave_out: args.leave_out,
        agents: args.agent_sessions,
    };
    // What is left out is left out of auto-memory too, so it is asked when that will be copied.
    let copies = memory.map_or(follows_unasked, |m| matches!(m, Switch::On));
    // A store that cannot be read is named in the report, and nothing is asked or written of it.
    let past = past_choices(dirs, &home, &sources, guided, copies, past);
    // Asked last, so answers written for the questions before it still reach them.
    let review_days = match args.review_days {
        None if guided => ask_days(before.as_ref())?,
        days => days,
    };
    // Whether Antigravity is here to be connected, and what they said about it. Connecting it
    // replaces a `brain` entry made by hand, so nothing connects it unasked.
    let agy = connect::antigravity_detected(&home) && !plugin::installed_antigravity_in(&home);
    let connect_agy = match args.connect_antigravity {
        Some(switch) => Some(matches!(switch, Switch::On)),
        None if agy && guided => {
            let held = agy_entry(&home);
            let answer = if held {
                ask_switch(
                    "Connect Antigravity to brain (replaces your existing brain entry)?",
                    false,
                    Some(Switch::Off),
                )?
            } else {
                ask_switch("Connect Antigravity to brain?", true, Some(Switch::On))?
            };
            Some(matches!(answer, Some(Switch::On)))
        }
        None => None,
    };
    // Asked of a person: `--guided`, or a bare setup at a terminal. One with any other flag, as
    // `--memory on`, does what the flag says; that, `--auto` and a script are never asked, so
    // nothing they run waits for input.
    let at_terminal = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    let interactive = guided || (bare && at_terminal);
    // Connecting writes into Codex's own folder, so it is only ever done by an answer to this
    // question, as the Antigravity one is: Enter takes the default shown, which is on, or off over
    // a `brain` entry connecting would replace, or may, where Codex's config cannot be read. One
    // already as a connect would leave it is not asked about, and no more input connects nothing.
    let codex = connect::codex_found().then(|| connect::codex_entry(dirs));
    let connect_codex = match codex {
        Some(entry) if interactive && entry != CodexEntry::Connected => {
            let warning = match entry {
                CodexEntry::Other => " (replaces your existing brain entry)",
                CodexEntry::Unreadable => {
                    " (its config.toml cannot be read, so a brain entry in it may be replaced)"
                }
                CodexEntry::Missing | CodexEntry::Connected => "",
            };
            let held = !warning.is_empty();
            let asked = format!(
                "Connect Codex to brain{warning}? It runs {}",
                guided::this_brain("connect codex")
            );
            let on_enter = if held { Switch::Off } else { Switch::On };
            matches!(ask_switch(&asked, !held, Some(on_enter))?, Some(Switch::On))
        }
        _ => false,
    };

    create_dir_private(&dirs.data)?;
    let vault = make_vault(&root)?;
    let kept = keep_record(dirs, &vault.root, &recorded)?;
    // The writer makes the store and the index; a running daemon does, or this setup when none is.
    if let Some(_writer) = Lock::try_acquire(&writer_lock(dirs))? {
        crate::daemon::writer_index(dirs, &vault, clock.now())?;
    }
    {
        let held = Lock::acquire(&dirs.data.join(offer::LOCK))?;
        if let Err(e) = offer::tidy(&dirs.data, clock, &held) {
            eprintln!("{}", terminal(&format!("brain: {e:#}")));
        }
    }
    // Before the config, as the folder and the index are: whoever finds it finds this settled.
    let kept_from = before.as_ref().and_then(|c| c.memory.projects.clone());
    let copied_from = kept_from
        .or_else(|| memory_folder.clone())
        .filter(|_| copies);
    let past_line = past
        .and_then(|past| {
            sessions::choose(dirs, clock.now(), &sources, copied_from.as_deref(), &past)
        })
        .unwrap_or_else(|e| sessions::unreadable(&e));
    let found = memory_folder.clone();
    let mut sent = true;
    let config = Config::update(dirs, |before| {
        let mut config = before.unwrap_or_else(|| Config::new(vault.root.clone(), me.clone()));
        sent = config.usage.send;
        // A command run while setup was asking may have changed either.
        if vault_given {
            name_vault(dirs, &mut config, &vault.root, kept)?;
        }
        if me_given {
            config.me = me.clone();
        }
        let wanted = match memory {
            Some(switch) => Some(switch),
            // A no recorded while setup was asking still counts.
            None => (follows_unasked && !config.memory.off).then_some(Switch::On),
        };
        match wanted {
            Some(Switch::On) => {
                let folder = config.memory.projects.take().or(found);
                config.memory.on(folder);
            }
            Some(Switch::Off) => config.memory.off(),
            None => {}
        }
        if let Some(send) = send {
            config.usage.send = matches!(send, Switch::On);
        }
        if review_days.is_some() {
            config.review.days = review_days;
        }
        config.setup.ran = Some(clock.today());
        Ok(config)
    })?;
    if config.usage.send != sent {
        usage::mark_switched(dirs, clock.today())?;
    }

    let memory_line = match &config.memory.projects {
        Some(folder) => format!(
            "Auto-memory: followed from {}; its copies are private notes. One that looks like it \
             holds a key or password is not copied: a note in its place says so (`brain status` \
             names them); a key written in plain prose is not caught. `brain memory unfollow` stops \
             following.",
            folder.display()
        ),
        None if !config.memory.off && memory_folder.is_none() => format!(
            "Auto-memory: no folder at {} yet; `brain memory follow <folder>` follows one later.",
            projects.display()
        ),
        None => "Auto-memory: not followed; `brain setup --memory on` follows it.".into(),
    };
    let usage_line = if config.usage.send {
        "Usage counts to omit: on; `brain usage off` stops them."
    } else {
        "Usage counts to omit: off."
    };
    println!(
        "{}",
        terminal(&format!(
            "brain is set up for {} over {}.\n{memory_line}\n{usage_line}\n{past_line}",
            config.me,
            config.vault.display()
        ))
    );
    // Asked first: a daemon started below takes the lock itself.
    let writing = Lock::is_held(&writer_lock(dirs));
    // A brain that already had a config may have a daemon the person stopped.
    let restarted = if before.is_none() {
        cli::start_daemon(dirs);
        false
    } else {
        cli::restart_daemon(dirs)
    };
    if writing && !restarted {
        println!(
            "A brain that is already running was not restarted. Stop it and start it again, or it \
             goes on working as the release it started as."
        );
    }
    if !plugin::written(dirs) {
        println!(
            "To connect Claude Code, run `brain connect claude-code`, then start a new session."
        );
    }
    if agy {
        let hint =
            "To connect Antigravity, run `brain connect antigravity`, then start a new session.";
        match connect_agy {
            Some(true) => {
                // Setup is done by now, so a tool that is not there only costs this line.
                if let Err(e) = connect::antigravity(dirs, None, &[], &connect::Seat::default()) {
                    eprintln!(
                        "{}",
                        terminal(&format!("Antigravity was not connected: {e:#}"))
                    );
                    println!("{hint}");
                }
            }
            Some(false) => {}
            None => println!("{hint}"),
        }
    }
    let hint = guided::this_brain("connect codex");
    if !connect_codex {
        let line = match codex {
            None => format!(
                "Codex is not on this computer's PATH; once it is, run {hint} to connect it."
            ),
            Some(CodexEntry::Missing) => {
                format!("To connect Codex, run {hint}, then start a new session.")
            }
            Some(CodexEntry::Unreadable) => format!(
                "Codex's config.toml cannot be read, so brain cannot tell whether Codex is \
                 connected. Once it can be, run {hint} to connect it, which replaces a brain \
                 entry in it."
            ),
            Some(CodexEntry::Other) => format!(
                "Codex has a brain entry of its own. To replace it, run {hint}, then start a new \
                 session."
            ),
            Some(CodexEntry::Connected) => "Codex is already connected to brain.".into(),
        };
        println!("{}", terminal(&line));
        // A connect says this too, and it is all that one would do to a Codex already connected.
        if codex == Some(CodexEntry::Connected)
            && let Some(said) = connect::codex_hooks_left_alone(dirs)
        {
            eprintln!("{}", terminal(&said));
        }
    } else if let Err(e) = connect::codex(dirs, None, &[], &connect::Seat::default()) {
        eprintln!("{}", terminal(&format!("Codex was not connected: {e:#}")));
        println!("{}", terminal(&format!("To connect Codex, run {hint}.")));
    }
    // Last, once the notes folder is there: it asks, so a script or `--auto` only hears how.
    if interactive {
        if let Err(e) = guided::run(dirs) {
            eprintln!("{}", terminal(&format!("brain: {e:#}")));
        }
    } else {
        println!(
            "{}",
            terminal(&format!(
                "To bring in your ChatGPT, Claude and Gemini history, run {}",
                guided::this_brain("import guided")
            ))
        );
    }
    Ok(())
}

/// Whether Antigravity's MCP config already holds a `brain` entry, made by hand or by an earlier
/// connect.
fn agy_entry(home: &Path) -> bool {
    std::fs::read(home.join(".gemini/config/mcp_config.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .is_some_and(|c| c["mcpServers"]["brain"].is_object())
}

/// What past sessions come to: the flags given, and in guided setup an answer to each of the
/// rest. Unless they said no, an unanswered switch is on.
fn past_choices(
    dirs: &Dirs,
    home: &Path,
    sources: &[sessions::TranscriptSource],
    guided: bool,
    memory: bool,
    given: Choices,
) -> anyhow::Result<Choices> {
    let before = sessions::recorded(dirs)?;
    let said_no = before
        .as_ref()
        .is_some_and(|s| s.switch == Some(sessions::Recorded::Off));
    let mut past = given;
    if past.switch.is_none() {
        let answered = match guided {
            // Enter changes nothing: a shown `off` stays recorded.
            true => ask_switch(
                "Read past Claude Code, Codex and Antigravity sessions?",
                !said_no,
                None,
            )?,
            false => None,
        };
        past.switch = answered.or((!said_no).then_some(Switch::On));
    }
    // The rest is asked only about what will be read.
    let sessions = matches!(past.switch, Some(Switch::On));
    if !guided || !(sessions || memory) {
        return Ok(past);
    }
    if sessions && past.days.is_none() {
        let kept = before.as_ref().map_or(DAYS, |s| s.days).to_string();
        past.days = loop {
            match ask("Days of sessions to keep (7 to 365)", &kept)? {
                Some(answer) if !answer.is_empty() => match answer.parse() {
                    Ok(days) => break Some(days),
                    Err(_) => println!("type a number of days"),
                },
                _ => break None,
            }
        };
    }
    if past.leave_out.is_empty() {
        let answer = ask(
            "Folders to leave out of sessions and auto-memory, separated by commas",
            "",
        )?
        .unwrap_or_default();
        past.leave_out = answer
            .split(',')
            .map(str::trim)
            .filter(|folder| !folder.is_empty())
            .map(|folder| typed(home, folder.into()))
            .collect();
    }
    if sessions && past.agents.is_none() {
        let files = cli::plural(sessions::agent_files(sources), "agent file");
        past.agents = ask_switch(
            &format!("Also read what agents said? {files}"),
            before.is_some_and(|s| s.agents),
            None,
        )?;
    }
    Ok(past)
}

/// `None` for Enter, which keeps what is there, and for no more input.
fn ask_days(before: Option<&Config>) -> anyhow::Result<Option<u16>> {
    let kept = before.map_or(crate::config::REVIEW_DAYS, Config::review_days);
    loop {
        let answer = ask(
            &format!("Days until a note is checked again ({})", review_range()),
            &kept.to_string(),
        )?;
        match answer.as_deref() {
            None | Some("") => return Ok(None),
            Some(typed) => match typed.parse() {
                Ok(days) if REVIEW_RANGE.contains(&days) => return Ok(Some(days)),
                _ => println!("type a number from {}", review_range()),
            },
        }
    }
}

/// A typed answer meets no shell.
pub(crate) fn typed(home: &Path, given: PathBuf) -> PathBuf {
    match given.strip_prefix("~") {
        Ok(under) => home.join(under),
        Err(_) => given,
    }
}

/// The name to set up under: the one given, else the one set up before, else the computer's.
fn name(
    given: Option<String>,
    held: Option<String>,
    found: impl FnOnce() -> Option<String>,
) -> anyhow::Result<String> {
    given
        .or(held)
        .or_else(found)
        .context("brain setup needs your name: run brain setup --me <name>")
}

/// A question and what an empty answer keeps; `None` for no more input.
fn ask(question: &str, kept: &str) -> anyhow::Result<Option<String>> {
    print!("{}", terminal(&format!("{question} [{kept}]: ")));
    std::io::stdout().flush()?;
    let mut line = String::new();
    let read = std::io::stdin().read_line(&mut line)?;
    Ok((read > 0).then(|| line.trim().to_string()))
}

/// `on_enter` is what an empty answer chooses; no more input chooses nothing.
fn ask_switch(
    question: &str,
    kept: bool,
    on_enter: Option<Switch>,
) -> anyhow::Result<Option<Switch>> {
    loop {
        let kept = if kept { "on" } else { "off" };
        let answer = ask(&format!("{question} (on/off)"), kept)?;
        match answer.map(|a| a.to_ascii_lowercase()).as_deref() {
            None => return Ok(None),
            Some("") => return Ok(on_enter),
            Some("on" | "yes" | "y") => return Ok(Some(Switch::On)),
            Some("off" | "no" | "n") => return Ok(Some(Switch::Off)),
            Some(_) => println!("type on or off"),
        }
    }
}

/// `path` with as much of it as exists resolved, so two spellings of one folder compare equal
/// even while it is not there: a link on the way, or the form Windows keeps a path in.
pub(crate) fn resolved(path: &Path) -> PathBuf {
    path.canonicalize()
        .unwrap_or_else(|_| match (path.parent(), path.file_name()) {
            (Some(parent), Some(name)) => resolved(parent).join(name),
            _ => path.to_path_buf(),
        })
}

/// The folder setup works over: the one given, else the one set up before, else brain's own.
fn notes_folder(
    home: &Path,
    given: Option<PathBuf>,
    configured: Option<PathBuf>,
) -> anyhow::Result<PathBuf> {
    let root = match (given, &configured) {
        (Some(given), _) => typed(home, given),
        (None, Some(old)) => old.clone(),
        (None, None) => return default_folder(home),
    };
    ensure!(root.is_absolute(), "give the notes folder as a full path");
    if let Some(old) = configured
        && resolved(&root) == resolved(&old)
    {
        // Never made again, named or not: it may be on a disk that is not connected.
        ensure!(
            old.is_dir(),
            "the vault folder {} is not there; connect it or name another with --vault",
            old.display()
        );
    }
    Ok(root)
}

/// `~/brain`, or `~/brain-notes`, whichever is first free to be brain's.
fn default_folder(home: &Path) -> anyhow::Result<PathBuf> {
    let layout = Layout::default();
    let free = |root: &Path| match std::fs::read_dir(root) {
        _ if is_link(root) => false,
        Ok(mut entries) => {
            entries.all(|e| e.is_ok_and(|e| e.file_name() == ".DS_Store"))
                || [&layout.inbox, &layout.memory]
                    .iter()
                    .all(|folder| root.join(folder).is_dir())
        }
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    };
    ["brain", "brain-notes"]
        .iter()
        .map(|name| home.join(name))
        .find(|root| free(root))
        .context(
            "the folders brain and brain-notes in your home folder hold other things; name a \
             notes folder with --vault",
        )
}

/// The memory folder to follow, when it is one: a link is kept as what it points at, since the
/// pass follows no link.
pub fn followable(projects: &Path) -> Option<PathBuf> {
    projects.canonicalize().ok().filter(|p| p.is_dir())
}

/// Refuses a folder holding far more than notes, a git repository only when the folder was not
/// `named`, since a notes folder synced with git is a vault once its owner names it. Asked before
/// anything reads the notes under `root`.
pub fn check_reach(root: &Path, named: bool) -> anyhow::Result<()> {
    let what = if std::env::home_dir().is_some_and(|home| resolved(root) == resolved(&home)) {
        Some("your home folder")
    } else if !named && root.join(".git").exists() {
        Some("a code repository")
    } else if root.canonicalize().is_ok_and(|r| r.parent().is_none()) {
        Some("the root of the disk")
    } else {
        None
    };
    if let Some(what) = what {
        bail!(
            "{} is {what}; brain would read and search every note in it, so name your notes \
             folder with --vault",
            root.display()
        );
    }
    Ok(())
}

/// What brain's record says of `root`, once it is a folder brain may take, writing nothing.
pub(crate) fn take_folder(
    dirs: &Dirs,
    root: &Path,
    named: bool,
    configured: Option<&Path>,
) -> anyhow::Result<Recorded> {
    // First: recognition can read every note under the folder.
    check_reach(root, named)?;
    let recorded = recorded(dirs, root)?;
    // A folder on record is brain's already, wherever it is now.
    let ours = match recorded {
        Recorded::No | Recorded::Fresh => configured,
        _ => Some(root),
    };
    check_vault(root, ours)?;
    Ok(recorded)
}

/// Refuses a folder that is not there to be made, or that is the person's own, unless it is
/// `ours`: the vault already configured, or one on record.
fn check_vault(root: &Path, ours: Option<&Path>) -> anyhow::Result<()> {
    // Making `typo/../notes` makes `typo`, and only then does it open as `notes`: unchecked.
    ensure!(
        root.exists() || !root.components().any(|part| part == Component::ParentDir),
        "{} is not there; give the notes folder as a path without `..`",
        root.display()
    );
    if ours.is_none_or(|ours| resolved(root) != resolved(ours)) {
        ensure!(
            !is_found(root),
            "pointing brain at notes you already keep comes in a later release; for now brain \
             starts you a fresh notes folder"
        );
    }
    Ok(())
}

/// Whether `root` is the person's own: its walk reads a note holding no id, or it is an Obsidian
/// vault with no note yet. A folder that cannot be opened is neither, and `make_vault` says what
/// is wrong with it.
fn is_found(root: &Path) -> bool {
    let Ok(vault) = Vault::open(root) else {
        return false;
    };
    let mut empty = true;
    let unnumbered = vault.walk().any(|entry| match entry {
        Entry::Note { rel, place } => {
            empty = false;
            vault
                .read(&rel)
                .ok()
                .and_then(|raw| Note::parse(&rel, &raw, place).id)
                .is_none()
        }
        Entry::Skipped { .. } => false,
    });
    unnumbered || (empty && vault.root.join(".obsidian").is_dir())
}

/// A folder brain has a record of, found before anything is written.
pub(crate) enum Recorded {
    No,
    Here(String),
    /// It moved here. A writer rebinds it, this command when none is running.
    Moved(String),
    /// The person said it is the one.
    Said(String),
    /// The person said it is not the folder brain asked about: it starts a record of its own.
    Fresh,
}

/// What brain has on record of the folder `root`, asking the person when only they can say. A
/// store that cannot be read has nothing on record; its writer says what is wrong with it.
pub(crate) fn recorded(dirs: &Dirs, root: &Path) -> anyhow::Result<Recorded> {
    let Ok(root) = root.canonicalize() else {
        return Ok(Recorded::No);
    };
    let store = match Store::open(&dirs.data) {
        Ok(store) => store,
        Err(e) if e.is::<Updating>() => return Ok(Recorded::No),
        Err(e) => {
            eprintln!("{}", terminal(&format!("brain: {e:#}")));
            return Ok(Recorded::No);
        }
    };
    let (vault, question, moved) = match store.recognise(&root)? {
        Recognised::Known(vault) => return Ok(Recorded::Here(vault)),
        Recognised::Rebind(vault) => return Ok(Recorded::Moved(vault)),
        Recognised::New { .. } => return Ok(Recorded::No),
        Recognised::Ask(Doubt::Overlap { vault, path }) => (
            vault,
            format!(
                "brain last had your notes at {path}. Is this your notes folder, moved? (yes, \
                 or no to start a new record)"
            ),
            true,
        ),
        Recognised::Ask(Doubt::TwoFolders { recorded }) => (
            mark::read(&root)?
                .context("the folder's .brain is gone")?
                .id
                .to_string(),
            format!(
                "{recorded} and {} hold your notes: is this the one? (yes or no)",
                root.display()
            ),
            false,
        ),
    };
    let said = ask(&question, "leave it")?.map(|s| s.to_ascii_lowercase());
    match said.as_deref() {
        Some("yes" | "y") => Ok(Recorded::Said(vault)),
        // Only a no in words: Enter, or no more input, answers nothing.
        Some("no" | "n") if moved => Ok(Recorded::Fresh),
        _ => anyhow::bail!("brain left everything as it was"),
    }
}

/// Points brain's record at the folder the person named, and returns the vault whose record that
/// is. A folder that only moved is left to a running writer's own pass; their answer is written
/// whoever is running, since no pass can ask.
pub(crate) fn keep_record<'a>(
    dirs: &Dirs,
    root: &Path,
    recorded: &'a Recorded,
) -> anyhow::Result<Option<&'a str>> {
    let writer = Lock::try_acquire(&writer_lock(dirs))?;
    let vault = match recorded {
        Recorded::No => return Ok(None),
        Recorded::Fresh => {
            Store::open(&dirs.data)?.new_record(root)?;
            return Ok(None);
        }
        Recorded::Here(vault) => vault,
        Recorded::Moved(vault) => {
            if writer.is_some() {
                Store::open(&dirs.data)?.move_vault(vault, root)?;
            }
            vault
        }
        Recorded::Said(vault) => {
            Store::open(&dirs.data)?.move_vault(vault, root)?;
            vault
        }
    };
    println!("kept your record of these notes");
    Ok(Some(vault))
}

/// Names `root` as the notes folder in `config`. When the folder named there now is the one of the
/// record `vault`, kept at `root`, it is the same folder moved, and what names it moves too.
pub(crate) fn name_vault(
    dirs: &Dirs,
    config: &mut Config,
    root: &Path,
    vault: Option<&str>,
) -> anyhow::Result<()> {
    let moved = match vault {
        Some(vault) => Store::open(&dirs.data)?.vault_id(&config.vault)?.as_deref() == Some(vault),
        None => false,
    };
    match moved {
        true => config.move_vault(root),
        false => config.vault = root.to_path_buf(),
    }
    Ok(())
}

/// `root` as a vault, with the folders brain keeps in one, once `take_folder` has passed it.
pub fn make_vault(root: &Path) -> anyhow::Result<Vault> {
    if !root.exists() {
        create_dir_private(root)?;
    }
    let vault = Vault::open(root)?;
    let layout = &vault.layout;
    for folder in [
        &layout.inbox,
        &layout.private,
        &layout.memory,
        &layout.archive,
    ] {
        let path = vault.root.join(folder);
        if !path.exists() {
            create_dir_private(&path)?;
        }
    }
    Ok(vault)
}

#[cfg(test)]
mod tests {
    use super::name;

    #[test]
    fn no_name_anywhere_asks_for_one() {
        let held = name(None, Some("Test Person".into()), || None);
        assert_eq!(held.unwrap(), "Test Person");
        let refused = name(None, None, || None).unwrap_err().to_string();
        assert!(refused.contains("--me"), "{refused}");
    }
}
