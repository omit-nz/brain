//! `brain uninstall`: takes off this Mac what an install and `brain connect` put there. Notes,
//! brain's records and its settings are never touched. A step that fails says what to do by hand
//! and the rest still run, but brain itself stays, so that it can be run again.

use std::io::{BufRead, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};

use anyhow::Context;
use brain::{out, update};
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Privacy, is_link, remove, remove_any, write_atomic};
use brain_platform::process;
use brain_platform::service::{self, LoginItem};

use crate::config::Config;
use crate::setup::resolved;
use crate::zernio::{Secrets, SystemSecrets};
use crate::{
    callers, cli, codex_agents, connect, daemon, extension, meetings, plugin, remote, take_over,
};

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
    say(&plan(dirs, config.as_ref().ok().and_then(Option::as_ref)));
    if !yes()? {
        println!("Nothing was removed.");
        return Ok(());
    }

    let mut failed = false;
    let mut step = |done: anyhow::Result<()>| {
        if let Err(e) = done {
            eprintln!("{}", out::terminal(&format!("Not done: {e:#}")));
            failed = true;
        }
        failed
    };
    // A login item that stays would start again the daemon ended here.
    if !step(login_item()) {
        step(stopped(dirs));
    }
    step(unreachable(dirs));
    step(claude(dirs, &home));
    step(tools::codex_hooks(dirs));
    step(codex(dirs, &home));
    step(tools::gemini(dirs, &home));
    step(tools::antigravity(dirs, &home));
    // brain goes last, and only once nothing above needs it run again; its program files last
    // of all, so a step that fails here leaves them to run.
    let kept = step(feed(config, &SystemSecrets(dirs)))
        || step(team::forget(dirs))
        || step(recorder(dirs))
        || step(link(dirs, &home))
        || step(path_line(&home))
        || step(programs(dirs));
    if !kept {
        return Ok(());
    }
    let exe = installed(dirs);
    let then = if exe.exists() {
        format!(", then run `\"{}\" uninstall` again", exe.display())
    } else {
        String::new()
    };
    anyhow::bail!("some of brain is still here; deal with the lines that start with Not done{then}")
}

fn say(text: &str) {
    println!("{}", out::terminal(text));
}

fn plan(dirs: &Dirs, config: Option<&Config>) -> String {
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
It keeps:
  your notes, {notes}
  brain's records and data in {}
  its settings in {} and its logs in ~/Library/Logs/brain
A Claude Desktop extension is removed inside Claude Desktop, under Settings, Extensions.
If you turned `brain memory trim on`, answer no and run `brain memory trim undo` first.",
        dirs.bin.display(),
        dirs.data.display(),
        dirs.config.display(),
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

fn login_item() -> anyhow::Result<()> {
    let removed = cli::launchctl()?.uninstall().context(
        "the login item; `brain stop`, then delete nz.omit.brain.plist in ~/Library/LaunchAgents",
    )?;
    match removed {
        LoginItem::Removed => say("Removed the login item."),
        LoginItem::Anothers => say("Left the login item: it belongs to another brain."),
        LoginItem::LoadedElsewhere(other) => say(&format!(
            "Removed this home's login item. The one running is {}, so it is left running.",
            other.display()
        )),
        LoginItem::Absent => {}
    }
    Ok(())
}

/// Ends this brain's daemons: one launchd just unloaded, one `brain take-over` started by itself,
/// which no other command stops, and one run in a terminal.
fn stopped(dirs: &Dirs) -> anyhow::Result<()> {
    if service::SUPPORTED {
        take_over::end_daemons(dirs)?;
    }
    for _ in 0..50 {
        if !daemon::running(dirs) {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    anyhow::bail!(
        "brain's daemon is still running; run `brain stop`, or stop `brain daemon` where it runs"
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

/// `program args`, run from `home` so no project's own settings are read; `None` when there is no
/// such program.
fn tool(program: &str, args: &[&str], home: &Path) -> anyhow::Result<Option<Output>> {
    let ran = process::tool(program)
        .args(args)
        .current_dir(home)
        .stdin(Stdio::null())
        .output();
    match ran {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        ran => Ok(Some(ran.with_context(|| format!("running {program}"))?)),
    }
}

/// The output of a `tool` that has to work.
fn worked(program: &str, args: &[&str], home: &Path) -> anyhow::Result<String> {
    let out = tool(program, args, home)?.with_context(|| format!("{program} is not on PATH"))?;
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
fn server(program: &str, dirs: &Dirs, home: &Path) -> anyhow::Result<Server> {
    let Some(out) = tool(program, &["mcp", "get", "brain"], home)? else {
        return Ok(Server::NoTool);
    };
    let said = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() {
        let why = format!("{said}{}", String::from_utf8_lossy(&out.stderr));
        anyhow::ensure!(
            why.to_ascii_lowercase().contains("no mcp server"),
            "{program} mcp get brain failed: {}",
            why.trim()
        );
        return Ok(Server::Absent);
    }
    let exe = installed(dirs);
    let value = |name: &str| {
        said.lines().find_map(|line| {
            let (key, value) = line.trim().split_once(':')?;
            key.eq_ignore_ascii_case(name).then(|| value.trim())
        })
    };
    // One set for the home folder alone answers ahead of the one `brain connect` added, so
    // removing that one could take another brain's.
    if let Some(scope) = value("scope") {
        for (shown, flag) in [("Local", "local"), ("Project", "project")] {
            anyhow::ensure!(
                !scope.starts_with(shown),
                "{program} has a brain server set for your home folder alone; run `{program} mcp remove --scope {flag} brain` in your home folder first"
            );
        }
    }
    // Resolved, so a server added by hand through ~/.local/bin/brain is ours too.
    match value("command") {
        Some(command) if resolved(&found(Path::new(command))) == resolved(&exe) => Ok(Server::Ours),
        Some(_) => Ok(Server::Theirs),
        None if value("url").is_some() => Ok(Server::Theirs),
        // Codex shows no command for a server that is turned off.
        None => anyhow::bail!(
            "`{program} mcp get brain` does not say what the server runs; if it is turned off, turn it on"
        ),
    }
}

/// A removal that exits 0 can still have left the server there.
fn gone(program: &str, dirs: &Dirs, home: &Path) -> anyhow::Result<()> {
    anyhow::ensure!(
        server(program, dirs, home)? != Server::Ours,
        "{program} still has brain's server after removing it"
    );
    Ok(())
}

/// The MCP server, then the plugin and its marketplace when that is this brain's own folder.
fn claude(dirs: &Dirs, home: &Path) -> anyhow::Result<()> {
    let answer = server("claude", dirs, home).context("Claude Code")?;
    let remove_them = || -> anyhow::Result<()> {
        match answer {
            Server::NoTool => {
                anyhow::ensure!(
                    !plugin::written(dirs),
                    "claude is not on PATH; if you have removed Claude Code, delete {}",
                    plugin::shared_folder(dirs).display()
                );
                return Ok(());
            }
            Server::Ours => {
                worked(
                    "claude",
                    &["mcp", "remove", "--scope", "user", "brain"],
                    home,
                )?;
                gone("claude", dirs, home)?;
                say("Removed brain's MCP server from Claude Code.");
            }
            Server::Theirs => say("Left Claude Code's brain server: it runs another program."),
            Server::Absent => {}
        }
        if !plugin::written(dirs) {
            return Ok(());
        }
        let folder = plugin::shared_folder(dirs);
        let listed = worked("claude", &["plugin", "marketplace", "list"], home)?;
        if listed.contains(&*folder.to_string_lossy()) {
            // Fails when they took the plugin out themselves; the marketplace still goes.
            let _ = tool("claude", &["plugin", "uninstall", "brain@brain"], home)?;
            worked(
                "claude",
                &["plugin", "marketplace", "remove", "brain"],
                home,
            )?;
            say("Removed brain's plugin from Claude Code.");
        }
        Ok(remove_any(&folder)?)
    };
    // Another brain's server is never in the advice.
    let server_too = if answer == Server::Theirs {
        ""
    } else {
        "`claude mcp remove --scope user brain`, "
    };
    remove_them().with_context(|| {
        format!("Claude Code; run {server_too}`claude plugin uninstall brain@brain` and `claude plugin marketplace remove brain`")
    })
}

/// The MCP server and the block in AGENTS.md, both left when the server is another brain's.
fn codex(dirs: &Dirs, home: &Path) -> anyhow::Result<()> {
    let program = connect::codex_program();
    let program = &*program.to_string_lossy();
    let answer = server(program, dirs, home).context("Codex")?;
    let remove_them = || -> anyhow::Result<()> {
        match answer {
            Server::Theirs => {
                say("Left Codex's brain server: it runs another program.");
                return Ok(());
            }
            Server::Ours => {
                worked(program, &["mcp", "remove", "brain"], home)?;
                gone(program, dirs, home)?;
                say("Removed brain's MCP server from Codex.");
            }
            // The block stays: it is all that says the server may still be there.
            Server::NoTool => {
                anyhow::ensure!(
                    !codex_agents::connected()?,
                    "codex is not on PATH; if you have removed Codex, take brain's block out of AGENTS.md"
                );
                return Ok(());
            }
            Server::Absent => {}
        }
        if codex_agents::connected()? {
            codex_agents::disconnect()?;
        }
        Ok(())
    };
    remove_them().context(
        "Codex; run `codex mcp remove brain` and take the lines from <!-- brain:begin --> to <!-- brain:end --> out of AGENTS.md in ~/.codex",
    )
}

/// Only `feed zernio connect` keeps a secret. It saves the accounts ticked, but a connect that
/// stopped part way can leave the key with none.
fn feed(config: anyhow::Result<Option<Config>>, secrets: &dyn Secrets) -> anyhow::Result<()> {
    match config {
        Ok(Some(c)) if !c.feed.zernio.accounts.is_empty() => feed_key(secrets),
        // A config that cannot be read may have had an account, so the key is looked for.
        Err(_) => feed_key(secrets),
        // With no account to go by, the key is looked for and a store that fails stops nothing.
        Ok(_) => {
            let _ = feed_key(secrets);
            Ok(())
        }
    }
}

fn feed_key(secrets: &dyn Secrets) -> anyhow::Result<()> {
    // A key that cannot be read may still be there, so it is forgotten all the same.
    if matches!(secrets.load(), Ok(None)) {
        return Ok(());
    }
    secrets
        .forget()
        .context("the Zernio key; delete the nz.omit.brain.feed item in Keychain Access")?;
    say("Removed the Zernio key from your keychain.");
    Ok(())
}

/// `~/.local/bin/brain`, only as a link into this install.
fn link(dirs: &Dirs, home: &Path) -> anyhow::Result<()> {
    let link = home.join(".local/bin/brain");
    if std::fs::read_link(&link).is_ok_and(|to| to.starts_with(&dirs.bin)) {
        remove(&link).with_context(|| format!("delete {} yourself", link.display()))?;
        say("Removed ~/.local/bin/brain.");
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
    edit().context("~/.zprofile; delete the line that ends in \"# added by brain.pkg\"")
}

/// The call recorder's program; its notes beside it are records. Refuses first where the release
/// folders cannot go, before the link and the PATH line that lead to them do.
fn recorder(dirs: &Dirs) -> anyhow::Result<()> {
    // Removing a link would leave the releases where they are.
    anyhow::ensure!(
        !is_link(&dirs.bin),
        "{0} is a link; move the program folder it points to back to {0}, in place of the link",
        dirs.bin.display()
    );
    delete(&extension::home(dirs, meetings::NAME).join("brain-meet"))
}

/// The release folders, the one that runs last: whatever else cannot go, it can be run again.
fn programs(dirs: &Dirs) -> anyhow::Result<()> {
    let running = update::install_dir(&dirs.bin);
    if let Ok(entries) = std::fs::read_dir(&dirs.bin) {
        for entry in entries {
            let path = entry?.path();
            if path != running {
                remove_any(&path).with_context(|| format!("delete {} yourself", path.display()))?;
            }
        }
    }
    delete(&dirs.bin)
}

fn delete(path: &Path) -> anyhow::Result<()> {
    if path.symlink_metadata().is_ok() {
        remove_any(path).with_context(|| format!("delete {} yourself", path.display()))?;
        say(&format!("Removed {}.", path.display()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::zernio::Key;

    struct Kept(Cell<bool>);

    impl Secrets for Kept {
        fn store(&self, _: &Key) -> std::io::Result<()> {
            Ok(())
        }
        fn load(&self) -> std::io::Result<Option<Key>> {
            Ok(self.0.get().then(|| Key::parse("k").unwrap()))
        }
        fn forget(&self) -> std::io::Result<bool> {
            Ok(self.0.replace(false))
        }
    }

    #[test]
    fn a_connected_feed_has_its_key_forgotten() {
        let kept = Kept(Cell::new(true));
        let config = |accounts: &[&str]| {
            let mut config = Config::new("/notes".into(), "me".into());
            config.feed.zernio.accounts = accounts.iter().map(|a| a.to_string()).collect();
            Ok(Some(config))
        };
        feed(config(&[]), &kept).unwrap();
        assert!(
            !kept.0.get(),
            "a connect that stopped part way keeps a key and no account"
        );
        kept.0.set(true);
        feed(Ok(None), &kept).unwrap();
        assert!(!kept.0.get(), "a config made again may have had an account");
        kept.0.set(true);
        feed(config(&["one"]), &kept).unwrap();
        assert!(!kept.0.get());
        feed(config(&["one"]), &kept).unwrap();
        kept.0.set(true);
        feed(Err(anyhow::anyhow!("not toml")), &kept).unwrap();
        assert!(
            !kept.0.get(),
            "an unreadable config may have had an account"
        );
    }

    #[test]
    fn the_path_line_is_the_one_the_installer_adds() {
        assert!(include_str!("../../../pkg/scripts/postinstall").contains(PATH_LINES[0]));
    }
}
