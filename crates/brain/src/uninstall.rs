//! `brain uninstall`: takes off this Mac what an install and `brain connect` put there. Notes,
//! brain's records and its settings are never touched. A step that fails says what to do about it,
//! and brain itself stays, so that it can be run again.
//!
//! This is its contract; `CONTEXT.md` points here, because what a session loads is limited, and
//! keeps the one rule a session that adds a connect needs. It runs on macOS, and in a debug build
//! on another Unix where `BRAIN_TEST_UNINSTALL=1`.
//!
//! It undoes an install and every `brain connect` after a yes at a terminal: the login item, this
//! brain's daemons however they were started, a running `brain remote on`, what it put in Claude
//! Code, Codex, Gemini CLI and Antigravity, a feed's and team sync's keys, `brain-meet`, the
//! `~/.local/bin/brain` link, both PATH lines brain.pkg has written, and last the releases. Each
//! is taken out only where it runs or leads to this install. Another brain's login item, `brain`
//! server, Codex hooks, Antigravity plugin or `~/.local/bin/brain` is left and said, and where brain
//! cannot tell it keeps the thing and says so.
//!
//! Claude Code and Codex each see one settings folder a run, so each is asked about every folder
//! brain knows of (`uninstall::places`: this shell's, the default, the callers' and those beside
//! the default that name this install), all listed before the yes. One beside it that its name
//! says is a copy (`.claude.bak`) is left and named. brain's block stays in an AGENTS.md another
//! Codex folder also reads, through a link, for a server that is not this brain's, or where that
//! folder's name says it is a copy and its files do not name this install: it is named, and no
//! tool runs on it.
//!
//! A call `brain meet` is recording or writing up refuses the whole of it, before anything goes.
//! So does whatever keeps brain from holding `update.lock` from the first removal to the last: an
//! update that has it, which keeps it until the plugins and the daemon are on the new release, a
//! `bin` that is a link or cannot be listed, or a lock file that cannot be opened. With no `bin`
//! there is no lock to hold. An update installs and starts nothing once its file or the install is
//! gone. From `bin`, `claude-plugin` and `agy-plugin` only what brain writes goes
//! (`update::holds_release`, `plugin::unwrite`); anything else there stays and is named.
//!
//! Notes, records, settings and logs stay, and nothing is written into the config.
//!
//! After a step that fails the others still run, but for these, which the next run does:
//! - a login item that stays keeps its daemon, which it would only start again;
//! - what is left of one tool, in one folder of it, waits once a step of its own has failed there:
//!   of Codex the hooks, the server and the block, in that order, and none of them goes where there
//!   is no Codex to ask about the server;
//! - brain's `claude-plugin` folder, which every Claude Code folder reads, waits once any of those
//!   has failed;
//! - while a step before the keys has failed, brain is still in use, so the keys, `brain-meet`, the
//!   link and the PATH lines stay;
//! - a link that cannot go keeps the PATH lines, which stay while `~/.local/bin` holds anything;
//! - the program goes only once nothing has failed.
//!
//! What a new install or connect writes outside the data folder belongs here too, and in
//! `tests/it/uninstall/stubs/whole.rs`, which compares every file before and after.

use std::io::{BufRead, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};

use anyhow::Context;
use brain::{out, update};
use brain_platform::dirs::Dirs;
use brain_platform::fs::{
    Lock, Privacy, is_link, remove, remove_any, remove_empty_dir, write_atomic,
};
use brain_platform::process::{self, posix_word};
use brain_platform::service::{self, LoginItem};

use crate::config::Config;
use crate::setup::resolved;
use crate::uninstall::places::Place;
use crate::{
    callers, cli, codex_agents, connect, daemon, extension, mcp, meetings, plugin, remote,
    take_over,
};

mod feed;
mod places;
mod team;
mod tools;

/// The lines brain.pkg has added to `~/.zprofile`: the one `pkg/scripts/postinstall` adds, and the
/// one it added up to 0.14.1.
const PATH_LINES: [&str; 2] = [
    r#"case ":$PATH:" in *":$HOME/.local/bin:"*) ;; *) export PATH="$HOME/.local/bin:$PATH" ;; esac # added by brain.pkg"#,
    r#"export PATH="$HOME/.local/bin:$PATH" # added by brain.pkg"#,
];

/// Whether this runs here. A debug build on another Unix runs it where a test asks, against the
/// test's own stubs, so that all but the ending of a daemon is tested there too.
fn supported() -> bool {
    let asked = || std::env::var_os("BRAIN_TEST_UNINSTALL").is_some_and(|v| v == "1");
    service::SUPPORTED || (service::STUBBED && asked())
}

pub fn run(dirs: &Dirs) -> anyhow::Result<()> {
    anyhow::ensure!(
        supported(),
        "brain uninstall works on macOS only in this release; docs/install.md says how to remove brain by hand"
    );
    let home = std::env::home_dir().context("no home folder")?;
    let config = Config::find(dirs);
    let [claudes, codexes] = places::all(dirs, &home)?;
    say(&plan(
        dirs,
        config.as_ref().ok().and_then(Option::as_ref),
        [&claudes, &codexes],
        &places::copies(dirs, &home, [&claudes, &codexes]),
    ));
    if !yes()? {
        println!("Nothing was removed.");
        return Ok(());
    }
    anyhow::ensure!(
        !recording(dirs),
        "a call is being recorded or written up, so nothing was removed; \
         end it where `brain meet` runs, then run this again"
    );

    let mut failed = false;
    let mut step = |done: anyhow::Result<()>| {
        if let Err(e) = done {
            not_done(&e);
            failed = true;
        }
        failed
    };
    // Before anything goes, and until all of it has: an update starts a daemon and writes the
    // plugins again.
    let mut no_update = None;
    let needed = step(updates_held(dirs).map(|held| no_update = held)) || {
        // A login item that stays would start again the daemon ended here.
        if !step(login_item(dirs)) {
            step(stopped(dirs));
        }
        step(unreachable(dirs));
        step(claude(dirs, &claudes));
        step(each(&codexes, |at| codex(dirs, &home, &codexes, at)));
        step(tools::gemini(dirs, &home));
        step(tools::antigravity(dirs, &home))
    };
    // Who keeps brain because a tool could not be dealt with keeps its keys and its link. Past
    // that each goes whatever became of the others, and the program files last, only once nothing
    // needs them run again.
    let kept = needed
        || {
            step(feed::run(dirs, config));
            step(team::forget(dirs));
            step(recorder(dirs));
            // A link that stays would be taken for another program that needs the PATH line.
            step(link(dirs, &home).and_then(|()| path_line(&home)))
        }
        || step(programs(dirs));
    if !kept {
        return Ok(());
    }
    let exe = installed(dirs);
    let then = if exe.exists() {
        format!(
            ", then run `{}{} uninstall` again",
            mcp::brain_home(),
            posix_word(&exe.to_string_lossy())
        )
    } else {
        String::new()
    };
    anyhow::bail!("some of brain is still here; deal with the lines that start with Not done{then}")
}

fn say(text: &str) {
    println!("{}", out::terminal(text));
}

fn not_done(e: &anyhow::Error) {
    eprintln!("{}", out::terminal(&format!("Not done: {e:#}")));
}

/// `take_out` for each of `places`, whatever became of the others. Every failure but the last is
/// said here.
fn each<T>(places: &[T], take_out: impl Fn(&T) -> anyhow::Result<()>) -> anyhow::Result<()> {
    let mut failed = Ok(());
    for place in places {
        if let Err(e) = take_out(place)
            && let Err(before) = std::mem::replace(&mut failed, Err(e))
        {
            not_done(&before);
        }
    }
    failed
}

/// Whether a `brain meet` records a call or writes one up: it holds the lock in that call's own
/// folder while it does. A folder that cannot be looked at is not one it could record into.
fn recording(dirs: &Dirs) -> bool {
    std::fs::read_dir(extension::home(dirs, meetings::NAME).join("work"))
        .into_iter()
        .flatten()
        .flatten()
        .any(|call| Lock::is_held(&call.path().join("lock")))
}

fn plan(
    dirs: &Dirs,
    config: Option<&Config>,
    [claudes, codexes]: [&[Place]; 2],
    copies: &[PathBuf],
) -> String {
    let list = |folders: &mut dyn Iterator<Item = &PathBuf>| {
        let all: Vec<_> = folders.map(|folder| folder.display().to_string()).collect();
        all.join(", ")
    };
    let folders = |places: &[Place]| {
        let once = places::by_folder(places);
        list(&mut once.iter().map(|same| &same[0].folder))
    };
    let copies = match copies {
        [] => String::new(),
        copies => format!(
            "\nIt leaves alone what looks like a copy of one: {}. If you use one, do the same for it.",
            list(&mut copies.iter())
        ),
    };

    let notes = config.map_or_else(
        || "wherever you keep them".to_string(),
        |c| format!("in {}", c.vault.display()),
    );
    format!(
        "brain uninstall removes:
  the login item that runs brain's daemon
  what brain connect added to Claude Code, Codex, Gemini CLI and Antigravity
  a Zernio key and team sync's keys, if brain kept any in your keychain
  brain's program files in {} and the call recorder, brain-meet
  ~/.local/bin/brain, if it links to this install
  the PATH line brain.pkg added to ~/.zprofile, unless ~/.local/bin holds anything else
It looks for Claude Code in {} and for Codex in {}.
If you connected one while CLAUDE_CONFIG_DIR or CODEX_HOME named another folder, answer no and run
this again with that set.{copies}
Once it is gone, brain no longer stops a secret you paste into Claude Code.
It keeps:
  your notes, {notes}
  brain's records and data in {}
  its settings in {} and its logs in ~/Library/Logs/brain
A Claude Desktop extension is removed inside Claude Desktop, under Settings, Extensions.
If you turned `brain memory trim on`, answer no and run `{}brain memory trim undo` first.",
        dirs.bin.display(),
        folders(claudes),
        folders(codexes),
        dirs.data.display(),
        dirs.config.display(),
        mcp::brain_home(),
    )
}

/// Only a person at a terminal says yes, and only a yes is one.
fn yes() -> anyhow::Result<bool> {
    anyhow::ensure!(
        callers::at_terminal(),
        "brain uninstall asks before it removes anything, so run it in a terminal"
    );
    print!("Remove brain from this computer? [y/n] ");
    std::io::stdout().flush()?;
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line)?;
    Ok(matches!(
        line.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

fn login_item(dirs: &Dirs) -> anyhow::Result<()> {
    // The failure may be in finding whose it is, so the advice has the person look.
    let removed = cli::launchctl()?.uninstall().with_context(|| {
        format!(
            "the login item; look at nz.omit.brain.plist in ~/Library/LaunchAgents, \
             and delete it only if it runs this brain, {}",
            installed(dirs).display()
        )
    })?;
    match removed {
        LoginItem::Removed => say("Removed the login item."),
        LoginItem::Anothers => say("Left the login item: it belongs to another brain."),
        LoginItem::LoadedElsewhere(other) => say(&format!(
            "Removed this home's login item. The one running is {}, so it is left running.",
            other.display()
        )),
        LoginItem::Unasked(why) => anyhow::bail!(
            "the login item is kept, as launchd could not be asked whether it runs ({why}); \
             run this again from a Terminal window on the desktop"
        ),
        LoginItem::Absent => {}
    }
    Ok(())
}

/// Ends this brain's daemons: one launchd just unloaded, one `brain take-over` started by itself,
/// which no other command stops, and one run in a terminal.
fn stopped(dirs: &Dirs) -> anyhow::Result<()> {
    if service::SUPPORTED {
        take_over::end_daemons(dirs).context(
            "brain's daemon; stop `brain daemon` where it runs, or log out and in again",
        )?;
    }
    for _ in 0..50 {
        if !daemon::running(dirs) {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    // `brain stop` is never named: it unloads whichever brain's login item is loaded.
    anyhow::bail!(
        "brain's daemon is still running; stop `brain daemon` where it runs, or log out and in again"
    )
}

/// Stops a `brain remote on` that serves this brain.
fn unreachable(dirs: &Dirs) -> anyhow::Result<()> {
    if remote::serving(dirs) {
        say(&remote::off(dirs)?);
    }
    Ok(())
}

/// Whose the `brain` MCP server of an AI tool is.
#[derive(PartialEq)]
enum Server {
    NoTool,
    Absent,
    Ours,
    Theirs,
}

/// `program args`, run from `/`, which has no settings of its own: a server set for one folder
/// alone would answer ahead of the one `brain connect` added. With `at` it sees that folder.
/// `None` when there is no such program.
fn tool(program: &str, args: &[&str], at: Option<&Place>) -> anyhow::Result<Option<Output>> {
    let mut command = process::tool(program);
    if let Some(at) = at {
        at.tell(&mut command);
    }
    // What they print is read: colour codes round a folder would hide it.
    let ran = command
        .args(args)
        .env("NO_COLOR", "1")
        .env_remove("FORCE_COLOR")
        .env_remove("CLICOLOR_FORCE")
        .current_dir("/")
        .stdin(Stdio::null())
        .output();
    match ran {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        ran => Ok(Some(ran.with_context(|| format!("running {program}"))?)),
    }
}

/// The output of a `tool` that has to work.
fn worked(program: &str, args: &[&str], at: Option<&Place>) -> anyhow::Result<String> {
    let out = tool(program, args, at)?.with_context(|| format!("{program} is not on PATH"))?;
    anyhow::ensure!(
        out.status.success(),
        "{program} {} failed ({})",
        args.join(" "),
        out.status
    );
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn installed(dirs: &Dirs) -> PathBuf {
    update::install_dir(&dirs.bin).join(update::exe_name())
}

/// A command as a shell would find it: a bare name is looked up on PATH.
fn found(command: &Path) -> PathBuf {
    let on_path = || {
        std::env::split_paths(&std::env::var_os("PATH")?)
            .map(|folder| folder.join(command))
            .find(|path| path.is_file())
    };
    match command.parent() {
        Some(parent) if parent.as_os_str().is_empty() => {
            on_path().unwrap_or_else(|| command.to_path_buf())
        }
        _ => command.to_path_buf(),
    }
}

/// Ours is the one whose command is this install's binary.
fn server(program: &str, dirs: &Dirs, at: &Place) -> anyhow::Result<Server> {
    let typed = at.typed(program);
    let stuck = || {
        format!(
            "get `{typed} mcp get brain` working and run this again, \
             or see \"Removing brain\" in docs/install.md"
        )
    };
    let Some(out) = tool(program, &["mcp", "get", "brain"], Some(at)).with_context(stuck)? else {
        return Ok(Server::NoTool);
    };
    let said = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() {
        let why = format!("{said}{}", String::from_utf8_lossy(&out.stderr));
        if why.to_ascii_lowercase().contains("no mcp server") {
            return Ok(Server::Absent);
        }
        let failed = anyhow::anyhow!("{typed} mcp get brain failed: {}", why.trim());
        return Err(failed.context(stuck()));
    }
    let exe = installed(dirs);
    let value = |name: &str| {
        said.lines().find_map(|line| {
            let (key, value) = line.trim().split_once(':')?;
            key.eq_ignore_ascii_case(name).then(|| value.trim())
        })
    };
    // Resolved, so a server added by hand through ~/.local/bin/brain is ours too.
    match value("command") {
        Some(command) if resolved(&found(Path::new(command))) == resolved(&exe) => Ok(Server::Ours),
        Some(_) => Ok(Server::Theirs),
        None if value("url").is_some() => Ok(Server::Theirs),
        None if program == "claude" => anyhow::bail!(
            "`{typed} mcp get brain` does not say what the server runs, so brain could not tell \
             whose it is; see \"Removing brain\" in docs/install.md"
        ),
        // Codex shows no command for a server that is turned off.
        None => anyhow::bail!(
            "`{typed} mcp get brain` does not say what the server runs. If Codex has it turned \
             off, look at [mcp_servers.brain] in config.toml in {}: take that table out only if \
             it runs this brain, {}. If it runs something else, set `enabled = true` there, run \
             this again, which leaves it, then turn it off again",
            at.folder.display(),
            exe.display()
        ),
    }
}

/// Said where there is no tool to ask, so that silence never reads as nothing there.
fn unchecked(dirs: &Dirs, name: &str, program: &str) {
    say(&format!(
        "Could not check {name}: {program} is not on PATH. If it has a `brain` server that runs \
         {}, remove it there.",
        installed(dirs).display()
    ));
}

/// A removal that exits 0 can still have left the server there.
fn gone(program: &str, dirs: &Dirs, at: &Place) -> anyhow::Result<()> {
    anyhow::ensure!(
        server(program, dirs, at)? != Server::Ours,
        "{program} still has brain's server after removing it"
    );
    Ok(())
}

/// Whether `said`, what `claude plugin marketplace list` prints, has the `brain` marketplace
/// coming from `folder`. Each entry is a line ending in its name, then its source under it.
fn brains_marketplace(said: &str, folder: &Path) -> bool {
    let mut name = None;
    said.lines().map(str::trim).any(|line| {
        let Some(source) = line.strip_prefix("Source:") else {
            name = line.split_whitespace().last();
            return false;
        };
        let from = source
            .split_once('(')
            .and_then(|(_, rest)| rest.rsplit_once(')'));
        name == Some("brain")
            && from
                .is_some_and(|(from, _)| either(Path::new(unquoted(from)), folder, plugin::within))
    })
}

/// Claude Code puts curly quotes round a folder with a space in it; straight ones come off too.
fn unquoted(from: &str) -> &str {
    [('\u{201c}', '\u{201d}'), ('"', '"'), ('\'', '\'')]
        .into_iter()
        .find_map(|(open, close)| from.strip_prefix(open)?.strip_suffix(close))
        .unwrap_or(from)
}

/// Whether `said` holds `folder` other than as the start of a longer name.
fn names(said: &str, folder: &Path) -> bool {
    let folder = folder.to_string_lossy();
    said.match_indices(folder.as_ref()).any(|(at, found)| {
        !said[at + found.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '-' || c == '_')
    })
}

/// Whether brain's plugin for Claude Code is there, or a link in its place, which may lead nowhere.
fn plugin_there(dirs: &Dirs) -> bool {
    plugin::written(dirs) || is_link(&plugin::shared_folder(dirs))
}

/// Every folder first, and the plugin's own files once none of them reads those any more.
fn claude(dirs: &Dirs, places: &[Place]) -> anyhow::Result<()> {
    let folder = plugin::shared_folder(dirs);
    each(&places::by_folder(places), |same| {
        for at in same {
            if !claude_server(dirs, &folder, at)? {
                return Ok(());
            }
        }
        // One set of plugins however Claude Code is told of the folder, so it is asked once.
        claude_plugin(dirs, &folder, same[0])
    })?;
    if !plugin_there(dirs) {
        return Ok(());
    }
    unwritten(&folder, plugin::unwrite).context("Claude Code")
}

/// Takes the MCP server out, and says whether there is a Claude Code to ask for more. Each piece
/// of advice sits on the call it is for, so none is given before brain has looked.
fn claude_server(dirs: &Dirs, folder: &Path, at: &Place) -> anyhow::Result<bool> {
    let (name, typed) = (at.of("Claude Code"), at.typed("claude"));
    match server("claude", dirs, at)? {
        Server::NoTool => {
            anyhow::ensure!(
                !plugin_there(dirs),
                "{name}: claude is not on PATH; put it there and run this again, \
                 or, if you have removed Claude Code, delete {}",
                folder.display()
            );
            unchecked(dirs, &name, "claude");
            return Ok(false);
        }
        Server::Ours => {
            worked(
                "claude",
                &["mcp", "remove", "--scope", "user", "brain"],
                Some(at),
            )
            .with_context(|| format!("{name}; run `{typed} mcp remove --scope user brain`"))?;
            gone("claude", dirs, at).with_context(|| {
                format!("{name}; `{typed} mcp get brain` shows where it is set")
            })?;
            say(&format!("Removed brain's MCP server from {name}."));
        }
        Server::Theirs => say(&format!(
            "Left {name}'s brain server: it runs another program."
        )),
        Server::Absent => {}
    }
    Ok(true)
}

/// Takes the plugin and its marketplace out when that is this brain's own folder.
fn claude_plugin(dirs: &Dirs, folder: &Path, at: &Place) -> anyhow::Result<()> {
    if !plugin_there(dirs) {
        return Ok(());
    }
    let (name, typed) = (at.of("Claude Code"), at.typed("claude"));
    // A list that names the folder in a way brain cannot read is not one without it.
    let listed = || -> anyhow::Result<bool> {
        let said =
            worked("claude", &["plugin", "marketplace", "list"], Some(at)).with_context(|| {
                format!(
                    "{name}; get `{typed} plugin marketplace list` working and run this again, \
                     or see \"Removing brain\" in docs/install.md"
                )
            })?;
        if brains_marketplace(&said, folder) {
            return Ok(true);
        }
        anyhow::ensure!(
            !names(&said, folder) && !names(&said, &resolved(folder)),
            "{name}: `{typed} plugin marketplace list` names {}, but brain could not read it \
             there as its own marketplace, so it kept the folder; remove the marketplace that \
             comes from it, then run this again",
            folder.display()
        );
        Ok(false)
    };
    if listed()? {
        // Its exit is not read: it fails when they took the plugin out themselves, and removing
        // the marketplace uninstalls its plugin anyway (checked with Claude Code 2.1.358).
        let _ = tool(
            "claude",
            &["plugin", "uninstall", connect::PLUGIN],
            Some(at),
        )?;
        worked(
            "claude",
            &["plugin", "marketplace", "remove", "brain"],
            Some(at),
        )
        .with_context(|| {
            format!(
                "{name}; run `{typed} plugin uninstall {}` \
                 and `{typed} plugin marketplace remove brain`",
                connect::PLUGIN
            )
        })?;
        anyhow::ensure!(
            !listed()?,
            "{name} still lists brain's marketplace after removing it; \
             `{typed} plugin marketplace list` shows it"
        );
        say(&format!("Removed brain's plugin from {name}."));
    } else {
        say(&format!(
            "Left {name}'s plugins: `{typed} plugin marketplace list` shows none from {}. \
             If it shows a brain one, see which folder that comes from.",
            folder.display()
        ));
    }
    Ok(())
}

/// Takes the files `unwrite` knows out of `folder`. A linked one is the person's arrangement: the
/// link goes and what it leads to stays.
fn unwritten(folder: &Path, unwrite: fn(&Path) -> std::io::Result<()>) -> anyhow::Result<()> {
    if is_link(folder) {
        return delete(folder);
    }
    if !folder.try_exists()? {
        return Ok(());
    }
    unwrite(folder)
        .with_context(|| format!("delete brain's files in {} yourself", folder.display()))?;
    emptied(folder)
}

/// Why the block in `at`'s AGENTS.md stays, where another Codex folder reads the same file for a
/// server that is not this brain's, or may not be. One of this brain's gives the block up with the
/// rest.
fn block_in_use(
    program: &str,
    dirs: &Dirs,
    home: &Path,
    places: &[Place],
    at: &Place,
) -> Option<String> {
    let unless_used = |why: &str| {
        format!(
            "and {why}. If it does not use them, take out the lines from {} to {}",
            codex_agents::BEGIN,
            codex_agents::END
        )
    };
    places::sharing_agents(dirs, home, places, at)
        .iter()
        .find_map(|(other, copy)| {
            let why = if *copy {
                unless_used("its settings do not name this brain")
            } else {
                match server(program, dirs, other) {
                    Ok(Server::Ours | Server::Absent | Server::NoTool) => return None,
                    Ok(Server::Theirs) => "whose brain server runs another program".to_string(),
                    Err(_) => unless_used("brain could not tell what that runs"),
                }
            };
            Some(format!("{} reads the same file, {why}", other.of("Codex")))
        })
}

/// The hooks, the MCP server and the block in AGENTS.md, in that order, so that what fails leaves
/// what comes after it. The server is asked about first, before anything goes: with no Codex to
/// take it out, all three stay. The server and the block are left when it is another brain's.
fn codex(dirs: &Dirs, home: &Path, places: &[Place], at: &Place) -> anyhow::Result<()> {
    let program = connect::codex_program();
    let program = &*program.to_string_lossy();
    let (name, typed, folder) = (at.of("Codex"), at.typed(program), at.folder.display());
    let whose = server(program, dirs, at)?;
    if whose == Server::NoTool {
        let exe = installed(dirs);
        let connected = || -> anyhow::Result<bool> {
            Ok(codex_agents::connected(&at.folder)?
                || connect::has_codex_hooks(&at.folder, Some(&exe))?
                || places::codex_names_install(&at.folder, dirs))
        };
        // What is there is all that says the server may be too, so none of it goes alone.
        anyhow::ensure!(
            !connected().with_context(|| format!(
                "{name}: codex is not on PATH, and brain could not check AGENTS.md and hooks.json \
                 in {folder}; look at them, then run this again"
            ))?,
            "{name}: codex is not on PATH; put it there and run this again, or, if you have \
             removed Codex, take brain's block out of AGENTS.md in {folder}, and what runs this \
             brain, {}, out of hooks.json and config.toml there",
            exe.display()
        );
        unchecked(dirs, &name, "codex");
    }
    tools::codex_hooks(dirs, at)?;
    match whose {
        Server::NoTool => return Ok(()),
        Server::Theirs => {
            say(&format!(
                "Left {name}'s brain server: it runs another program."
            ));
            return Ok(());
        }
        Server::Ours => {
            worked(program, &["mcp", "remove", "brain"], Some(at))
                .with_context(|| format!("{name}; run `{typed} mcp remove brain`"))?;
            gone(program, dirs, at).with_context(|| {
                format!(
                    "{name}; look for [mcp_servers.brain] in config.toml in {folder} or another \
                     Codex config file, and take that table out only if it runs this brain, {}",
                    installed(dirs).display()
                )
            })?;
            say(&format!("Removed brain's MCP server from {name}."));
        }
        Server::Absent => {}
    }
    let take_out = || -> anyhow::Result<()> {
        if !codex_agents::connected(&at.folder)? {
            return Ok(());
        }
        match block_in_use(program, dirs, home, places, at) {
            Some(why) => say(&format!(
                "Left brain's lines in AGENTS.md in {folder}: {why}."
            )),
            None => codex_agents::disconnect(&at.folder)?,
        }
        Ok(())
    };
    take_out().with_context(|| {
        format!(
            "Codex; look at AGENTS.md in {folder}, and if it holds lines from \
             <!-- brain:begin --> to <!-- brain:end -->, take them out"
        )
    })
}

/// Whether `holds` of two paths as they are written, or with what exists of each resolved.
fn either(a: &Path, b: &Path, holds: fn(&Path, &Path) -> bool) -> bool {
    holds(a, b) || holds(&resolved(a), &resolved(b))
}

/// `~/.local/bin/brain`, only as a link into this install.
fn link(dirs: &Dirs, home: &Path) -> anyhow::Result<()> {
    let link = home.join(".local/bin/brain");
    let to = match std::fs::read_link(&link) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        // A program that is no link.
        Err(e) if e.kind() == ErrorKind::InvalidInput => {
            say("Left ~/.local/bin/brain: it is not a link, so it is not this install's.");
            return Ok(());
        }
        to => to.with_context(|| {
            let (link, bin) = (link.display(), dirs.bin.display());
            format!("look at {link}; delete it only if it links into {bin}")
        })?,
    };
    // A relative link starts from the folder it is in.
    if either(&link.with_file_name(&to), &dirs.bin, |a, b| {
        a.starts_with(b)
    }) {
        remove(&link).with_context(|| format!("delete {} yourself", link.display()))?;
        say("Removed ~/.local/bin/brain.");
    } else {
        say(&format!(
            "Left ~/.local/bin/brain: it links to {}, which is not this install.",
            to.display()
        ));
    }
    Ok(())
}

/// Takes brain.pkg's own line out of `~/.zprofile` and leaves every other byte. It stays while
/// `~/.local/bin` holds anything: other installers put programs there, `claude` among them, and
/// add no line of their own when the folder is already on PATH.
fn path_line(home: &Path) -> anyhow::Result<()> {
    let edit = || -> anyhow::Result<()> {
        // A linked profile, as dotfiles make one, is written where it really is.
        let file = match home.join(".zprofile").canonicalize() {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            file => file?,
        };
        let text = std::fs::read(&file)?;
        let kept: Vec<u8> = text
            .split_inclusive(|b| *b == b'\n')
            .filter(|line| {
                let line = line.strip_suffix(b"\n").unwrap_or(line);
                PATH_LINES.iter().all(|ours| line != ours.as_bytes())
            })
            .flatten()
            .copied()
            .collect();
        if kept == text {
            return Ok(());
        }
        let others = match std::fs::read_dir(home.join(".local/bin")) {
            Err(e) if e.kind() == ErrorKind::NotFound => false,
            entries => entries?.next().is_some(),
        };
        if others {
            say(
                "Kept the PATH line in ~/.zprofile: ~/.local/bin holds other programs that may need it.",
            );
        } else {
            let folder = file.parent().context("no folder")?;
            let name = file.file_name().context("no file name")?;
            // A profile that is brain's line alone is one brain.pkg made. A linked one is emptied,
            // so the link keeps its target.
            if kept.is_empty() && !is_link(&home.join(".zprofile")) {
                remove(&file)?;
            } else {
                write_atomic(folder, Path::new(name), &kept, Privacy::Normal)?;
            }
            say("Removed brain.pkg's PATH line from ~/.zprofile.");
        }
        Ok(())
    };
    edit().context(
        "~/.zprofile; if it has a line that ends in \"# added by brain.pkg\", \
         delete it only if nothing else is in ~/.local/bin",
    )
}

/// The update lock, held until brain is gone so that no `brain update` puts any of it back. Refuses
/// while an update holds it, and where the release folders cannot go, before anything does.
fn updates_held(dirs: &Dirs) -> anyhow::Result<Option<Lock>> {
    // Through a link, the releases are in a folder that may not be brain's to empty.
    anyhow::ensure!(
        !is_link(&dirs.bin),
        "{0} is a link; if the folder it points to holds only this brain's programs, \
         move it back to {0}, in place of the link",
        dirs.bin.display()
    );
    // Looked at as `programs` will, so that what stops it is said while all of it is still there.
    match std::fs::read_dir(&dirs.bin) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        entries => entries.with_context(|| format!("look at {}", dirs.bin.display()))?,
    };
    let lock = dirs.bin.join(update::UPDATE_LOCK);
    let held = Lock::try_acquire(&lock).with_context(|| format!("look at {}", lock.display()))?;
    anyhow::ensure!(
        held.is_some(),
        "a `brain update` is running, so nothing was removed; let it finish or stop it"
    );
    Ok(held)
}

/// The call recorder's program; its notes beside it are records.
fn recorder(dirs: &Dirs) -> anyhow::Result<()> {
    delete(&extension::home(dirs, meetings::NAME).join("brain-meet"))
}

/// The release folders and nothing else in `bin`. The one that runs goes last: whatever else
/// cannot go, it can be run again.
fn programs(dirs: &Dirs) -> anyhow::Result<()> {
    let entries = match std::fs::read_dir(&dirs.bin) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        entries => entries.with_context(|| format!("look at {}", dirs.bin.display()))?,
    };
    let mut releases = Vec::new();
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_dir()
            && entry
                .file_name()
                .to_str()
                .is_some_and(update::holds_release)
        {
            releases.push(entry.path());
        }
    }
    releases.push(update::install_dir(&dirs.bin));
    releases.push(dirs.bin.join(update::UPDATE_LOCK));
    for path in releases {
        remove_any(&path).with_context(|| format!("delete {} yourself", path.display()))?;
    }
    emptied(&dirs.bin)
}

/// Removes `folder` when brain's own files were all it held. Anything else stays and is named.
fn emptied(folder: &Path) -> anyhow::Result<()> {
    let names = || -> std::io::Result<Vec<String>> {
        std::fs::read_dir(folder)?
            .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
            .collect()
    };
    let mut left = names().with_context(|| format!("look at {}", folder.display()))?;
    if left.is_empty() {
        remove_empty_dir(folder)
            .with_context(|| format!("delete {} yourself", folder.display()))?;
        say(&format!("Removed {}.", folder.display()));
    } else {
        left.sort();
        say(&format!(
            "Kept {}: brain's own files are gone from it, and these stay: {}",
            folder.display(),
            left.join(", ")
        ));
    }
    Ok(())
}

fn delete(path: &Path) -> anyhow::Result<()> {
    let by_hand = || format!("delete {} yourself", path.display());
    match path.symlink_metadata() {
        // A folder that cannot be searched may still hold it.
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        found => found.with_context(by_hand)?,
    };
    remove_any(path).with_context(by_hand)?;
    say(&format!("Removed {}.", path.display()));
    Ok(())
}

#[cfg(test)]
mod tests;
