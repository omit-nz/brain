//! What `brain connect` leaves in Codex's hooks, in Gemini CLI and in Antigravity. Each names the
//! program it runs, so only what runs this install is taken out. Gemini CLI and Antigravity have
//! no command that says what a server runs, so the file each keeps its servers in is read, and
//! only the tool's own command changes it.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::Context;
use brain_platform::dirs::Dirs;
use brain_platform::process::shell_word;
use serde_json::Value;

use super::places::Place;
use super::{Server, found, installed, say, unwritten, worked};
use crate::setup::resolved;
use crate::{connect, plugin};

/// Takes this brain's hooks out of `hooks.json`, and says which brain hooks stay there.
pub(super) fn codex_hooks(dirs: &Dirs, at: &Place) -> anyhow::Result<()> {
    let exe = installed(dirs);
    let by_hand = || {
        format!(
            "Codex; look at hooks.json in {}, and take out the hooks that run this brain, {}",
            at.folder.display(),
            exe.display()
        )
    };
    if connect::remove_codex_hooks(&at.folder, Some(&exe)).with_context(by_hand)? {
        say(&format!("Removed brain's hooks from {}.", at.of("Codex")));
    }
    // Codex may have no `brain` server to say that another brain is there.
    if connect::has_codex_hooks(&at.folder, None).with_context(by_hand)? {
        say(&format!(
            "Left the brain hooks in {}: as far as brain can tell, they run another program than \
             this brain, {}. If one of them runs it, take that one out.",
            at.folder.join("hooks.json").display(),
            exe.display()
        ));
    }
    Ok(())
}

/// `text` with a space for each character of a `//` or `/* */` comment, so that an error still
/// names the right place. Gemini CLI allows comments in its settings.
fn uncommented(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        let comment = match chars.peek() {
            Some(next @ ('/' | '*')) if c == '/' && !quoted => *next,
            _ => {
                out.push(c);
                match c {
                    '"' => quoted = !quoted,
                    '\\' if quoted => out.extend(chars.next()),
                    _ => {}
                }
                continue;
            }
        };
        chars.next();
        out.push_str("  ");
        let mut last = ' ';
        for c in chars.by_ref() {
            out.push(if c == '\n' { c } else { ' ' });
            if (comment == '/' && c == '\n') || (comment == '*' && last == '*' && c == '/') {
                break;
            }
            last = c;
        }
    }
    out
}

/// `file` as JSON: `None` where it is not there, or cannot be read as JSON and never names brain.
fn json(file: &Path) -> anyhow::Result<Option<Value>> {
    let unread = || format!("brain cannot read {}", file.display());
    let text = match std::fs::read_to_string(file) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        text => text.with_context(unread)?,
    };
    let text = uncommented(text.trim_start_matches('\u{feff}'));
    match serde_json::from_str(&text) {
        Ok(value) => Ok(Some(value)),
        Err(_) if !text.contains("brain") => Ok(None),
        Err(e) => Err(e).with_context(|| {
            format!(
                "{} is not JSON brain can read, so it cannot tell what is in it; put it right \
                 where this says, then run this again",
                file.display()
            )
        }),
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
            worked(program, args, None).with_context(|| {
                format!(
                    "{name}; run `{} {}`, or, if you have removed {name}, \
                     take `brain` out of mcpServers in {}",
                    shell_word(program),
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
        &connect::gemini_settings(home),
        dirs,
    )
}

/// Whether the plugin Antigravity has installed as `brain` runs this install in its hooks.
fn plugin_is_ours(home: &Path, dirs: &Dirs) -> anyhow::Result<Option<bool>> {
    fn runs(value: &Value, exe: &Path) -> bool {
        match value {
            Value::String(text) => connect::runs(text, exe),
            Value::Array(all) => all.iter().any(|v| runs(v, exe)),
            Value::Object(all) => all.values().any(|v| runs(v, exe)),
            _ => false,
        }
    }
    let Some(hooks) = json(&connect::antigravity_hooks(home))? else {
        return Ok(None);
    };
    Ok(Some(runs(&hooks, &installed(dirs))))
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
            worked(agy, &["plugin", "uninstall", "brain"], None).with_context(|| {
                format!(
                    "Antigravity; run `{} plugin uninstall brain`, or, if you have removed \
                     Antigravity, delete {}",
                    shell_word(agy),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_comments_are_blanked_and_each_place_is_kept() {
        for (text, left) in [
            ("{\"a\": \"// b /* c */\"}", "{\"a\": \"// b /* c */\"}"),
            (r#"{"a\\": "\"//"} // b"#, r#"{"a\\": "\"//"}     "#),
            ("1 // a\n2", "1     \n2"),
            ("1 /*/ \"\n**/ 2", "1      \n    2"),
            ("1 /* open", "1        "),
            ("a / b", "a / b"),
        ] {
            assert_eq!(uncommented(text), left, "{text}");
        }
    }
}
