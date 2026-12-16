//! `brain connect`: registers the installed brain as an AI tool's MCP server, and for Claude Code
//! its hooks as a plugin, through that tool's own commands, so brain never edits another app's
//! settings or instructions.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};

use anyhow::Context;
use brain::update;
use brain_platform::dirs::Dirs;
use brain_platform::service;

use crate::config::Config;
use crate::plugin;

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
pub fn claude_code(dirs: &Dirs, name: Option<&str>, indexes: &[PathBuf]) -> anyhow::Result<()> {
    let exe = prepare(dirs, name, indexes)?;
    let status = register("claude", &["--scope", "user"], |add| {
        add.args(["brain", "--"]).arg(&exe);
        serve(add, "claude-code", name);
    })
    .context("running claude; is Claude Code installed and on your PATH?")?;
    // The remove above has already run, so a brain connected before is gone too.
    anyhow::ensure!(
        status.success(),
        "claude mcp add failed ({status}); brain is not connected to Claude Code now, so run brain connect claude-code again"
    );
    hooks(dirs, &exe).context(
        "Claude Code can search your brain, but the hooks are not connected; run brain connect claude-code again",
    )?;
    println!("Claude Code can now search your brain; start a new session.");
    Ok(())
}

/// `brain connect codex`: the MCP server only. Codex runs no session start hook, so its first
/// call of the server is given what a session starts with.
pub fn codex(dirs: &Dirs, name: Option<&str>, indexes: &[PathBuf]) -> anyhow::Result<()> {
    let exe = prepare(dirs, name, indexes)?;
    let status = register("codex", &[], |add| {
        add.arg("brain");
        for place in places() {
            add.args(["--env", &place]);
        }
        add.arg("--").arg(&exe);
        serve(add, "other", name);
    })
    .context("running codex; is Codex installed and on your PATH?")?;
    anyhow::ensure!(
        status.success(),
        "codex mcp add failed ({status}); brain is not connected to Codex now, so run brain connect codex again"
    );
    println!("Codex can now search your brain; start a new session.");
    Ok(())
}

/// `brain connect gemini`: as for Codex, in `gemini mcp add`'s own shape. Its scope is the
/// project unless said, its `-e` goes before the name, and it takes no `--`.
pub fn gemini(dirs: &Dirs, name: Option<&str>, indexes: &[PathBuf]) -> anyhow::Result<()> {
    let exe = prepare(dirs, name, indexes)?;
    let status = register("gemini", &["--scope", "user"], |add| {
        for place in places() {
            add.args(["-e", &place]);
        }
        add.arg("brain").arg(&exe);
        serve(add, "other", name);
    })
    .context("running gemini; is Gemini CLI installed and on your PATH?")?;
    anyhow::ensure!(
        status.success(),
        "gemini mcp add failed ({status}); brain is not connected to Gemini CLI now, so run brain connect gemini again"
    );
    println!("Gemini CLI can now search your brain; start a new session.");
    Ok(())
}

/// `brain connect antigravity`: the MCP server through `agy mcp add`, and a plugin of hooks and
/// a skill through `agy plugin install`.
pub fn antigravity(dirs: &Dirs, name: Option<&str>, indexes: &[PathBuf]) -> anyhow::Result<()> {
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
    let folder = plugin::write_antigravity(dirs, &exe)?;
    let status = register(&agy, &[], |add| {
        for place in places() {
            add.args(["-e", &place]);
        }
        add.args(["brain", "--"]).arg(&exe);
        serve(add, "antigravity", name);
    })
    .context("running agy")?;
    anyhow::ensure!(
        status.success(),
        "agy mcp add failed ({status}); brain is not connected to Antigravity now, so run brain connect antigravity again"
    );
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
/// follows the scope of the add, the server's name first or after the tool's own flags.
fn register(
    program: impl AsRef<std::ffi::OsStr>,
    scope: &[&str],
    entry: impl FnOnce(&mut Command),
) -> std::io::Result<ExitStatus> {
    let mcp = |verb| {
        let mut command = tool(program.as_ref());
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
    add.status()
}

/// A command for an AI tool found on PATH. Rust looks for `name.exe` alone on Windows, so a tool
/// npm installs as `name.cmd` (Codex, Gemini CLI) is found here.
fn tool(program: impl AsRef<OsStr>) -> Command {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let exts: &[&str] = if cfg!(windows) {
        &["exe", "cmd", "bat"]
    } else {
        &[]
    };
    Command::new(on_path(program.as_ref(), &path, exts))
}

/// The first `program.<ext>` in a folder of `path`, trying `exts` in order, or `program` as given.
fn on_path(program: &OsStr, path: &OsStr, exts: &[&str]) -> OsString {
    for dir in std::env::split_paths(path) {
        for ext in exts {
            let mut name = program.to_os_string();
            name.push(".");
            name.push(ext);
            let found = dir.join(name);
            if found.is_file() {
                return found.into_os_string();
            }
        }
    }
    program.to_os_string()
}

/// The arguments the installed brain serves with.
fn serve(command: &mut Command, door: &str, name: Option<&str>) {
    command
        .args(["mcp", "--door", door])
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
fn hooks(dirs: &Dirs, exe: &Path) -> anyhow::Result<()> {
    plugin::quotable(exe)?;
    // An installed brain from before `hook` exits 2 on it, which blocks every prompt.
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
    let folder = plugin::write(dirs, exe)?;
    let _ = tool("claude")
        .args(["plugin", "marketplace", "remove", "brain"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let add = ["plugin", "marketplace", "add"];
    claude(tool("claude").args(add).arg(folder))?;
    claude(tool("claude").args(["plugin", "install", "brain@brain"]))
}

fn claude(command: &mut Command) -> anyhow::Result<()> {
    let status = command.status().context("running claude")?;
    anyhow::ensure!(status.success(), "claude plugin failed ({status})");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use brain_platform::fs::{Privacy, write_atomic};

    fn put(dir: &Path, name: &str, text: impl AsRef<[u8]>) {
        write_atomic(dir, Path::new(name), text.as_ref(), Privacy::Normal).unwrap();
    }

    #[test]
    fn a_cmd_shim_is_found_when_exe_is_not() {
        let dir = tempfile::tempdir().unwrap();
        put(dir.path(), "codex.cmd", "");
        let path = std::env::join_paths([dir.path()]).unwrap();
        let found = on_path(OsStr::new("codex"), &path, &["exe", "cmd", "bat"]);
        assert_eq!(found, dir.path().join("codex.cmd").into_os_string());
    }

    #[test]
    fn exe_wins_over_cmd_in_the_same_folder() {
        let dir = tempfile::tempdir().unwrap();
        put(dir.path(), "codex.cmd", "");
        put(dir.path(), "codex.exe", "");
        let path = std::env::join_paths([dir.path()]).unwrap();
        let found = on_path(OsStr::new("codex"), &path, &["exe", "cmd", "bat"]);
        assert_eq!(found, dir.path().join("codex.exe").into_os_string());
    }

    #[test]
    fn the_first_folder_on_path_wins_over_a_later_exe() {
        let (first, later) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        put(first.path(), "codex.cmd", "");
        put(later.path(), "codex.exe", "");
        let path = std::env::join_paths([first.path(), later.path()]).unwrap();
        let found = on_path(OsStr::new("codex"), &path, &["exe", "cmd", "bat"]);
        assert_eq!(found, first.path().join("codex.cmd").into_os_string());
    }

    /// `register` runs an npm shim: Rust alone looks for `codex.exe`, so this fails if `register`
    /// spawns the bare name. The program is a full path, which `on_path` keeps whole.
    #[cfg(windows)]
    #[test]
    fn register_runs_a_cmd_shim() {
        let dir = tempfile::tempdir().unwrap();
        let calls = dir.path().join("calls");
        put(
            dir.path(),
            "codex.cmd",
            format!("@echo %* >> \"{}\"\r\n", calls.display()),
        );
        let status = register(dir.path().join("codex"), &[], |add| {
            add.arg("brain");
        })
        .unwrap();
        assert!(status.success());
        let said = std::fs::read_to_string(calls).unwrap();
        assert!(
            said.contains("mcp remove brain") && said.contains("mcp add brain"),
            "{said}"
        );
    }

    #[test]
    fn a_tool_that_is_not_there_stays_its_own_name() {
        let dir = tempfile::tempdir().unwrap();
        let path = std::env::join_paths([dir.path()]).unwrap();
        assert_eq!(
            on_path(OsStr::new("codex"), &path, &["exe", "cmd"]),
            OsString::from("codex")
        );
    }
}
