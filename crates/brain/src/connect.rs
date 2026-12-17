//! `brain connect`: registers the installed brain as an AI tool's MCP server, and for Claude Code
//! its hooks as a plugin, through that tool's own commands, so brain never edits another app's
//! settings. The two files it writes in another app's folder are Codex's: a marked block in
//! AGENTS.md, and brain's own entries in `hooks.json`.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};

use anyhow::Context;
use brain::update;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Privacy, create_dir_private, is_folder, is_link, write_atomic};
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

/// `brain connect codex`: the MCP server, brain's block in Codex's AGENTS.md and brain's two hooks
/// in its `hooks.json`. Until the person trusts the hooks in `/hooks`, Codex skips them, so the
/// first call of the server is still given what a session starts with.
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
    // Neither needs the other, so one that cannot be added does not cost the person the other.
    let instructions = crate::codex_agents::connect().context(
        "Codex can search your brain, but its instructions are not added; once the cause that follows is put right, run brain connect codex again",
    );
    let hooks = codex_hooks(&exe).context(
        "Codex can search your brain, but the hooks are not connected; once the cause that follows is put right, run brain connect codex again",
    );
    every([instructions, hooks])?;
    println!("Codex can now search your brain; start a new session.");
    Ok(())
}

/// Brain's hooks in `$CODEX_HOME/hooks.json`, the rest of the file as it was. Codex has no command
/// to add one, and skips a hook until the person trusts it in `/hooks`. A file brain cannot read
/// as Codex's hooks is left alone, and said.
fn codex_hooks(exe: &Path) -> anyhow::Result<()> {
    let command = |point: &str| -> anyhow::Result<String> {
        let path = plugin::quotable(exe)?;
        Ok(hook_command(
            path,
            point,
            std::env::consts::FAMILY == "windows",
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
    let Some(merged) = merge_codex_hooks(kept.as_deref(), &start, &prompt) else {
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
fn hook_command(path: &str, point: &str, windows: bool) -> String {
    if windows {
        format!("& '{path}' hook --door codex {point}")
    } else {
        format!("'{path}' hook --door codex {point} || true")
    }
}

/// `existing` with brain's entry for each of its two events replaced by one running `start` or
/// `prompt`, and every other hook as it was; `None` when it is not a hooks file brain can add to.
fn merge_codex_hooks(existing: Option<&str>, start: &str, prompt: &str) -> Option<String> {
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
        drop_brains(list, command);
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
fn drop_brains(list: &mut Vec<serde_json::Value>, command: &str) {
    use serde_json::Value;
    list.retain_mut(|entry| {
        let Some(inner) = entry.get_mut("hooks").and_then(Value::as_array_mut) else {
            return true;
        };
        let before = inner.len();
        inner.retain(|h| {
            !h.get("command")
                .and_then(Value::as_str)
                .is_some_and(|c| is_brains(c, command))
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
        drop_brains(list, &hook_command("brain", point, false));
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

/// `brain connect codex --remove`: brain's block out of AGENTS.md, its two hooks out of
/// `hooks.json` and its server out of Codex. None needs another, so each is tried.
pub fn disconnect_codex() -> anyhow::Result<()> {
    let block = crate::codex_agents::disconnect();
    let hooks = remove_codex_hooks();
    let server = remove_codex_server();
    every([block, hooks, server])?;
    println!("Codex no longer runs brain.");
    Ok(())
}

fn remove_codex_server() -> anyhow::Result<()> {
    let why = match process::tool("codex")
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
/// `brain` (or `brain.exe`) wherever it was installed.
fn is_brains(found: &str, ours: &str) -> bool {
    fn split(c: &str) -> Option<(&str, &str)> {
        let c = c.trim();
        c.strip_suffix("|| true")
            .unwrap_or(c)
            .trim_end()
            .rsplit_once(" hook ")
            .map(|(program, point)| (program.trim_end_matches(['\'', '"']), point))
    }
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
    add.status()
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
    knows_hooks(exe)?;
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
    use super::{hook_command, is_brains, merge_codex_hooks};

    #[test]
    fn windows_codex_runs_the_quoted_path_with_the_call_operator() {
        assert_eq!(
            hook_command(r"C:\Program Files\brain\brain.exe", "prompt", true),
            r"& 'C:\Program Files\brain\brain.exe' hook --door codex prompt"
        );
        assert_eq!(
            hook_command("/opt/brain", "prompt", false),
            "'/opt/brain' hook --door codex prompt || true"
        );
    }

    #[test]
    fn a_command_with_the_call_operator_is_brains_only_when_it_runs_brain_for_the_same_point() {
        let ours = hook_command(r"C:\b\brain.exe", "prompt", true);
        for mine in [
            r#"& "C:\old place\brain.exe" hook --door codex prompt"#,
            r#""C:\old place\brain.exe" hook --door codex prompt"#,
            r"& C:\old\brain.exe hook --door codex prompt",
        ] {
            assert!(is_brains(mine, &ours), "{mine}");
        }
        for theirs in [
            r#"& "C:\tools\other.exe" hook --door codex prompt"#,
            r#"& "C:\b\brain.exe" hook --door codex session-start"#,
            r#"& "C:\b\brain.exe" hook --door codex prompt --verbose"#,
            r#"& "C:\b\brain.exe" hook prompt"#,
        ] {
            assert!(!is_brains(theirs, &ours), "{theirs}");
        }
    }

    #[test]
    fn the_older_windows_form_is_replaced_by_the_new_one_and_the_persons_hook_stays() {
        let old = r#"{"hooks": {"UserPromptSubmit": [
            {"hooks": [{"type": "command", "command": "\"C:\\old place\\brain.exe\" hook --door codex prompt"}]},
            {"hooks": [{"type": "command", "command": "& \"C:\\tools\\other.exe\" hook --door codex prompt"}]}]}}"#;
        let start = hook_command(r"C:\b\brain.exe", "session-start", true);
        let prompt = hook_command(r"C:\b\brain.exe", "prompt", true);
        let merged = merge_codex_hooks(Some(old), &start, &prompt).unwrap();
        assert!(!merged.contains("old place"), "{merged}");
        assert!(merged.contains("other.exe"), "{merged}");
        assert_eq!(
            merged.matches("hook --door codex prompt").count(),
            2,
            "{merged}"
        );
    }
}
