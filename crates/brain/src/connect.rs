//! `brain connect`: registers the installed brain as an AI tool's MCP server, and for Claude Code
//! its hooks as a plugin, through that tool's own commands, so brain never edits another app's
//! settings. The one file it writes in another app's folder is Codex's AGENTS.md, a marked block.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};

use anyhow::Context;
use brain::update;
use brain_platform::dirs::Dirs;
use brain_platform::{process, service};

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
    if let Some(n) = name {
        crate::room::check_name(n)?;
    }
    let exe = installed(dirs)?;
    if !indexes.is_empty() {
        show_at_start(dirs, indexes)?;
    }
    let status = register(
        "claude",
        &["--scope", "user"],
        &[],
        &exe,
        "claude-code",
        name,
    )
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

/// `brain connect codex`: the MCP server, and brain's block in Codex's AGENTS.md. Codex has no
/// session start for hooks or an index to hang on.
pub fn codex(dirs: &Dirs, name: Option<&str>, indexes: &[PathBuf]) -> anyhow::Result<()> {
    if let Some(n) = name {
        crate::room::check_name(n)?;
    }
    anyhow::ensure!(
        indexes.is_empty(),
        "an index is what a Claude Code session starts with; Codex has none"
    );
    let exe = installed(dirs)?;
    // Codex starts a server with only a few of the caller's variables, so the ones that say where
    // the brain is go into the entry.
    let places: Vec<String> = ["BRAIN_HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME"]
        .iter()
        .filter_map(|name| Some(format!("{name}={}", std::env::var(name).ok()?)))
        .collect();
    let env: Vec<&str> = places.iter().flat_map(|place| ["--env", place]).collect();
    let status = register("codex", &[], &env, &exe, "other", name)
        .context("running codex; is Codex installed and on your PATH?")?;
    anyhow::ensure!(
        status.success(),
        "codex mcp add failed ({status}); brain is not connected to Codex now, so run brain connect codex again"
    );
    crate::codex_agents::connect().context(
        "Codex can search your brain, but its instructions are not added; once the cause that follows is put right, run brain connect codex again",
    )?;
    println!("Codex can now search your brain; start a new session.");
    Ok(())
}

/// `<program> mcp remove` then `<program> mcp add`, so a second connect replaces the first. The
/// remove's result is ignored: a first connect has nothing to remove.
fn register(
    program: &str,
    scope: &[&str],
    env: &[&str],
    exe: &Path,
    door: &str,
    name: Option<&str>,
) -> std::io::Result<ExitStatus> {
    let mcp = |verb| {
        let mut command = process::tool(program);
        command.args(["mcp", verb]).args(scope).arg("brain");
        command
    };
    let _ = mcp("remove")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    mcp("add")
        .args(env)
        .arg("--")
        .arg(exe)
        .args(["mcp", "--door", door])
        // One word, so a name starting with `-` is never read as a flag.
        .args(name.map(|n| format!("--as={n}")))
        .status()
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
    let _ = process::tool("claude")
        .args(["plugin", "marketplace", "remove", "brain"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let add = ["plugin", "marketplace", "add"];
    claude(process::tool("claude").args(add).arg(folder))?;
    claude(process::tool("claude").args(["plugin", "install", "brain@brain"]))
}

fn claude(command: &mut Command) -> anyhow::Result<()> {
    let status = command.status().context("running claude")?;
    anyhow::ensure!(status.success(), "claude plugin failed ({status})");
    Ok(())
}
