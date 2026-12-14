//! `brain connect`: registers the installed brain as an AI tool's MCP server, and for Claude Code
//! its hooks as a plugin, through that tool's own commands, so brain never edits another app's
//! settings or instructions.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};

use anyhow::Context;
use brain::update;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Privacy, create_dir_private, is_folder, is_link, write_atomic};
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

/// `brain connect codex`: the MCP server, and brain's two hooks in Codex's `hooks.json`. Until the
/// person trusts the hooks in `/hooks`, Codex skips them, so the first call of the server is
/// still given what a session starts with.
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
    codex_hooks(&exe).context(
        "Codex can search your brain, but the hooks are not connected; once the cause that follows is put right, run brain connect codex again",
    )?;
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
    let home = match std::env::var_os("CODEX_HOME").filter(|h| !h.is_empty()) {
        Some(home) => PathBuf::from(home),
        None => std::env::home_dir()
            .context("this computer names no home folder")?
            .join(".codex"),
    };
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
        format!("& '{path}' hook {point}")
    } else {
        format!("'{path}' hook {point} || true")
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
        // A hook of the person's that shares an entry with brain's stays in it; an entry brain
        // emptied goes, one that was empty already stays.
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
        let mut ours = json!({"hooks": [{"type": "command", "command": command, "timeout": 5}]});
        if let Some(matcher) = matcher {
            ours["matcher"] = json!(matcher);
        }
        list.push(ours);
    }
    serde_json::to_string_pretty(&root).ok().map(|t| t + "\n")
}

/// Whether `found` is brain run for the same point as `ours`: one program, quoted or bare, named
/// `brain` wherever it was installed, then `hook` and the point and nothing else. A command that
/// sets a variable, runs brain through another program or adds an argument is the person's own.
fn is_brains(found: &str, ours: &str) -> bool {
    let parts = |c: &'_ str| -> Option<(String, String)> {
        let c = c.trim();
        let c = c.strip_suffix("|| true").unwrap_or(c).trim_end();
        let c = c.strip_prefix("& ").unwrap_or(c).trim_start();
        let (program, point) = c.rsplit_once(" hook ")?;
        let program = program.trim();
        let bare = match program.chars().next()? {
            q @ ('\'' | '"') => {
                let inner = program.strip_prefix(q)?.strip_suffix(q)?;
                // A second quoted word is another program run first, and `$` or a backtick in double quotes is run by the shell.
                if inner.contains(q) || (q == '"' && inner.contains(['$', '`'])) {
                    return None;
                }
                inner
            }
            // A bare program is a path: anything the shell would act on is the person's own.
            _ if !program
                .chars()
                .all(|c| c.is_alphanumeric() || "/\\._-:+@~".contains(c)) =>
            {
                return None;
            }
            _ => program,
        };
        let name = bare.rsplit(['/', '\\']).next()?;
        matches!(name, "brain" | "brain.exe").then(|| (name.to_string(), point.to_string()))
    };
    matches!((parts(found), parts(ours)), (Some((_, a)), Some((_, b))) if a == b)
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
        let mut command = Command::new(program.as_ref());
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
    let _ = Command::new("claude")
        .args(["plugin", "marketplace", "remove", "brain"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let add = ["plugin", "marketplace", "add"];
    claude(Command::new("claude").args(add).arg(folder))?;
    claude(Command::new("claude").args(["plugin", "install", "brain@brain"]))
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
            r"& 'C:\Program Files\brain\brain.exe' hook prompt"
        );
        assert_eq!(
            hook_command("/opt/brain", "prompt", false),
            "'/opt/brain' hook prompt || true"
        );
    }

    #[test]
    fn a_command_with_the_call_operator_is_brains_only_when_it_runs_brain_for_the_same_point() {
        let ours = hook_command(r"C:\b\brain.exe", "prompt", true);
        for mine in [
            r#"& "C:\old place\brain.exe" hook prompt"#,
            r#""C:\old place\brain.exe" hook prompt"#,
            r"& C:\old\brain.exe hook prompt",
        ] {
            assert!(is_brains(mine, &ours), "{mine}");
        }
        for theirs in [
            r#"& "C:\tools\other.exe" hook prompt"#,
            r#"& "C:\b\brain.exe" hook session-start"#,
            r#"& "C:\b\brain.exe" hook prompt --verbose"#,
            r#"& "C:\b\brain.exe" "x" hook prompt"#,
            r"& $env:X\brain.exe hook prompt",
        ] {
            assert!(!is_brains(theirs, &ours), "{theirs}");
        }
    }

    #[test]
    fn the_older_windows_form_is_replaced_by_the_new_one_and_the_persons_hook_stays() {
        let old = r#"{"hooks": {"UserPromptSubmit": [
            {"hooks": [{"type": "command", "command": "\"C:\\old place\\brain.exe\" hook prompt"}]},
            {"hooks": [{"type": "command", "command": "& \"C:\\tools\\other.exe\" hook prompt"}]}]}}"#;
        let start = hook_command(r"C:\b\brain.exe", "session-start", true);
        let prompt = hook_command(r"C:\b\brain.exe", "prompt", true);
        let merged = merge_codex_hooks(Some(old), &start, &prompt).unwrap();
        assert!(!merged.contains("old place"), "{merged}");
        assert!(merged.contains("other.exe"), "{merged}");
        assert_eq!(merged.matches("hook prompt").count(), 2, "{merged}");
    }

    #[test]
    fn the_file_is_written_with_its_keys_in_alphabetical_order() {
        let merged = merge_codex_hooks(Some(r#"{"zeta": 1, "alpha": 2}"#), "s", "p").unwrap();
        let (alpha, hooks, zeta) = (
            merged.find("alpha").unwrap(),
            merged.find("hooks").unwrap(),
            merged.find("zeta").unwrap(),
        );
        assert!(alpha < hooks && hooks < zeta, "{merged}");
    }
}
