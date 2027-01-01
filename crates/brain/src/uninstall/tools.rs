//! What `brain connect` leaves in Codex's hooks, in Gemini CLI and in Antigravity. Each names the
//! program it runs, so only what runs this install is taken out. Gemini CLI and Antigravity have
//! no command that says what a server runs, so the file each keeps its servers in is read, and
//! only the tool's own command changes it.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::Context;
use brain_platform::dirs::Dirs;
use serde_json::Value;

use super::{Server, found, installed, say, unwritten, worked};
use crate::setup::resolved;
use crate::{connect, plugin};

pub(super) fn codex_hooks(dirs: &Dirs) -> anyhow::Result<()> {
    if connect::remove_codex_hooks(Some(&installed(dirs))).with_context(|| {
        format!(
            "Codex; look at hooks.json in ~/.codex (or $CODEX_HOME), and take out the hooks that \
             run this brain, {}",
            installed(dirs).display()
        )
    })? {
        say("Removed brain's hooks from Codex.");
    }
    Ok(())
}

/// `file` as JSON: `None` where it is not there, or cannot be read as JSON and never names brain.
fn json(file: &Path) -> anyhow::Result<Option<Value>> {
    let unread = || format!("brain cannot read {}", file.display());
    let text = match std::fs::read_to_string(file) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        text => text.with_context(unread)?,
    };
    match serde_json::from_str(text.trim_start_matches('\u{feff}')) {
        Ok(value) => Ok(Some(value)),
        Err(_) if !text.contains("brain") => Ok(None),
        Err(e) => Err(e).with_context(unread),
    }
}

/// Whose the `brain` server in `file` is.
fn server(file: &Path, dirs: &Dirs) -> anyhow::Result<Server> {
    let Some(kept) = json(file)? else {
        return Ok(Server::Absent);
    };
    let entry = &kept["mcpServers"]["brain"];
    if entry.is_null() {
        return Ok(Server::Absent);
    }
    let ours = entry["command"]
        .as_str()
        .is_some_and(|command| resolved(&found(Path::new(command))) == resolved(&installed(dirs)));
    Ok(if ours { Server::Ours } else { Server::Theirs })
}

/// Takes `name`'s `brain` server out by `program args` when the one in `file` is this brain's.
fn take_out(
    name: &str,
    program: &str,
    args: &[&str],
    file: &Path,
    dirs: &Dirs,
) -> anyhow::Result<()> {
    match server(file, dirs).with_context(|| format!("{name}; look at its `brain` server"))? {
        Server::NoTool | Server::Absent => {}
        Server::Theirs => say(&format!(
            "Left {name}'s brain server: it runs another program."
        )),
        Server::Ours => {
            worked(program, args).with_context(|| {
                format!(
                    "{name}; run `{program} {}`, or, if you have removed {name}, \
                     take `brain` out of mcpServers in {}",
                    args.join(" "),
                    file.display()
                )
            })?;
            anyhow::ensure!(
                server(file, dirs)? != Server::Ours,
                "{name}: {} still has brain's server after removing it",
                file.display()
            );
            say(&format!("Removed brain's MCP server from {name}."));
        }
    }
    Ok(())
}

pub(super) fn gemini(dirs: &Dirs, home: &Path) -> anyhow::Result<()> {
    take_out(
        "Gemini CLI",
        "gemini",
        &["mcp", "remove", "--scope", "user", "brain"],
        &home.join(".gemini/settings.json"),
        dirs,
    )
}

/// Whether the plugin Antigravity has installed as `brain` runs this install in its hooks.
fn plugin_is_ours(home: &Path, dirs: &Dirs) -> anyhow::Result<Option<bool>> {
    fn runs(value: &Value, program: &str) -> bool {
        match value {
            Value::String(text) => text.contains(program),
            Value::Array(all) => all.iter().any(|v| runs(v, program)),
            Value::Object(all) => all.values().any(|v| runs(v, program)),
            _ => false,
        }
    }
    let Some(hooks) = json(&plugin::agy_installed(home).join("hooks.json"))? else {
        return Ok(None);
    };
    let exe = installed(dirs);
    Ok(Some([resolved(&exe), exe].iter().any(|exe| {
        runs(&hooks, &format!("'{}' hook ", exe.display()))
    })))
}

/// The server, the plugin Antigravity copied, and the copy brain staged for it.
pub(super) fn antigravity(dirs: &Dirs, home: &Path) -> anyhow::Result<()> {
    let agy = connect::find_agy(Some(home)).unwrap_or_else(|| PathBuf::from("agy"));
    let agy = &*agy.to_string_lossy();
    take_out(
        "Antigravity",
        agy,
        &["mcp", "remove", "brain"],
        &connect::antigravity_servers(home),
        dirs,
    )?;
    let ours = || plugin_is_ours(home, dirs).context("Antigravity; look at its `brain` plugin");
    match ours()? {
        None => {}
        Some(false) => say("Left Antigravity's brain plugin: it runs another program."),
        Some(true) => {
            worked(agy, &["plugin", "uninstall", "brain"]).with_context(|| {
                format!(
                    "Antigravity; run `{agy} plugin uninstall brain`, or, if you have removed \
                     Antigravity, delete {}",
                    plugin::agy_installed(home).display()
                )
            })?;
            anyhow::ensure!(
                ours()? != Some(true),
                "Antigravity still has brain's plugin in {} after removing it",
                plugin::agy_installed(home).display()
            );
            say("Removed brain's plugin from Antigravity.");
        }
    }
    unwritten(
        &dirs.data.join(plugin::AGY_FOLDER),
        plugin::unwrite_antigravity,
    )
    .context("Antigravity")
}
