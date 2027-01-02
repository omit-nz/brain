//! The Claude Code plugin: a marketplace folder brain writes into its own data folder, holding
//! hooks that each make one `brain hook <point>` call. Claude Code reads the folder where it is,
//! so an update only has to rewrite it.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use anyhow::Context;
use brain_note::floor::floors_enabled;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{
    Privacy, create_dir_private, is_link, remove, remove_empty_dir, write_atomic,
};
use brain_platform::process::powershell_quote;

use crate::callers::digest;
use crate::connect;
use crate::daemon::test_ms;

const FOLDER: &str = "claude-plugin";

/// Each file's template and where it goes in the folder.
const FILES: [(&str, &str); 10] = [
    (
        ".claude-plugin/marketplace.json",
        include_str!("../../../plugin/marketplace.json"),
    ),
    (
        "brain/.claude-plugin/plugin.json",
        include_str!("../../../plugin/plugin.json"),
    ),
    (
        "brain/hooks/hooks.json",
        include_str!("../../../plugin/hooks.json"),
    ),
    (
        "brain/monitors/monitors.json",
        include_str!("../../../plugin/monitors.json"),
    ),
    (
        "brain/skills/brain/SKILL.md",
        include_str!("../../../plugin/SKILL.md"),
    ),
    (
        "brain/commands/setup.md",
        include_str!("../../../plugin/setup.md"),
    ),
    // One tutorial under its three names: the plugin has no alias to lean on.
    (
        "brain/commands/tutorial.md",
        include_str!("../../../plugin/tutorial.md"),
    ),
    (
        "brain/commands/walkthrough.md",
        include_str!("../../../plugin/tutorial.md"),
    ),
    (
        "brain/commands/guide.md",
        include_str!("../../../plugin/tutorial.md"),
    ),
    (
        "brain/commands/help.md",
        include_str!("../../../plugin/help.md"),
    ),
];

/// `exe` as a hook command can name it.
pub fn quotable(exe: &Path) -> anyhow::Result<&str> {
    quotable_in(exe, std::env::consts::FAMILY == "windows")
}

/// `quotable` for a shell family: PowerShell, which runs Windows hooks, ends a single quoted
/// string at a typographic single quote as it does at the plain one.
fn quotable_in(exe: &Path, windows: bool) -> anyhow::Result<&str> {
    let path = exe.to_str().context("brain's path is not UTF-8")?;
    // The hook command quotes the path for a shell, which a single quote would end.
    let ends = |c: char| c == '\'' || (windows && powershell_quote(c));
    if let Some(quote) = path.chars().find(|&c| ends(c)) {
        let name = if quote == '\'' {
            "a single quote".to_string()
        } else {
            format!("a typographic single quote (U+{:04X})", quote as u32)
        };
        anyhow::bail!("{path} holds {name}, which a hook command cannot carry");
    }
    Ok(path)
}

/// Where a plugin for `caller` is staged under `base`: its own folder, named by a digest of the id
/// and never by the id; the one shared folder an earlier release wrote when it has none.
fn staged(base: &str, caller: Option<&str>) -> String {
    match caller {
        Some(id) => format!("{base}/{}", digest(id)),
        None => base.to_string(),
    }
}

/// Writes the plugin whose hooks call `exe` as `caller`, and returns the marketplace folder.
pub fn write(dirs: &Dirs, exe: &Path, caller: Option<&str>) -> anyhow::Result<PathBuf> {
    let folder = staged(FOLDER, caller);
    stage(dirs, exe, &folder, &FILES, caller)?;
    Ok(dirs.data.join(folder))
}

/// Writes each of `files` under `folder` in the data folder, with `exe` in its place and every
/// hook and monitor command carrying `caller`.
fn stage(
    dirs: &Dirs,
    exe: &Path,
    folder: &str,
    files: &[(&str, &str)],
    caller: Option<&str>,
) -> anyhow::Result<()> {
    let path = quotable(exe)?;
    let quoted = serde_json::to_string(path)?;
    let inside_json = &quoted[1..quoted.len() - 1];
    let carries = caller
        .map(|id| format!(" --caller {id}"))
        .unwrap_or_default();
    // A plugin may be written before anything else of brain's is.
    create_dir_private(&dirs.data)?;
    for (rel, template) in files {
        // A `.json` file takes the path as a string inside it; any other as it is.
        let exe = if rel.ends_with(".json") {
            inside_json
        } else {
            path
        };
        let text = template
            .replace("{{brain}}", exe)
            .replace("{{caller}}", &carries)
            .replace("{{version}}", env!("CARGO_PKG_VERSION"));
        let rel = Path::new(folder).join(rel);
        write_atomic(&dirs.data, &rel, text.as_bytes(), Privacy::Normal)
            .with_context(|| format!("writing {}", rel.display()))?;
    }
    Ok(())
}

/// Antigravity's plugin, staged here for `agy plugin install` to copy: its folder is the plugin.
pub(crate) const AGY_FOLDER: &str = "agy-plugin";

const AGY_FILES: [(&str, &str); 3] = [
    (
        "brain/plugin.json",
        include_str!("../../../plugin-agy/plugin.json"),
    ),
    (
        "brain/hooks.json",
        include_str!("../../../plugin-agy/hooks.json"),
    ),
    (
        "brain/skills/brain/SKILL.md",
        include_str!("../../../plugin-agy/SKILL.md"),
    ),
];

/// Writes the Antigravity plugin whose hooks call `exe` as `caller`, and returns the folder to
/// install.
pub fn write_antigravity(dirs: &Dirs, exe: &Path, caller: Option<&str>) -> anyhow::Result<PathBuf> {
    let folder = staged(AGY_FOLDER, caller);
    stage(dirs, exe, &folder, &AGY_FILES, caller)?;
    Ok(dirs.data.join(folder).join("brain"))
}

/// Whether `path` is a marketplace `write` makes under `folder`: the shared one, or a caller's own.
pub fn within(path: &Path, folder: &Path) -> bool {
    path == folder || (path.parent() == Some(folder) && path.file_name().is_some_and(is_digest))
}

/// Whether `name` is one `staged` gives a caller's folder.
fn is_digest(name: &OsStr) -> bool {
    name.to_str().is_some_and(|name| {
        name.len() == 16 && name.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// Removes the files `write` makes in `folder`, a caller's own too, and the folders that leaves
/// empty. No link is followed, and nothing else in `folder` is touched.
pub fn unwrite(folder: &Path) -> std::io::Result<()> {
    unstage_all(folder, &FILES)
}

/// `unwrite`, for what `write_antigravity` makes.
pub fn unwrite_antigravity(folder: &Path) -> std::io::Result<()> {
    unstage_all(folder, &AGY_FILES)
}

fn unstage_all(folder: &Path, files: &[(&str, &str)]) -> std::io::Result<()> {
    take_files(folder, files)?;
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        // A link is no folder here.
        if entry.file_type()?.is_dir() && is_digest(&entry.file_name()) {
            take_files(&entry.path(), files)?;
            remove_empty_dir(&entry.path())?;
        }
    }
    Ok(())
}

fn take_files(folder: &Path, files: &[(&str, &str)]) -> std::io::Result<()> {
    let mut folders = BTreeSet::new();
    for (rel, _) in files {
        let within = Path::new(rel)
            .ancestors()
            .skip(1)
            .filter(|a| !a.as_os_str().is_empty());
        if within.clone().any(|a| is_link(&folder.join(a))) {
            continue;
        }
        remove(&folder.join(rel))?;
        folders.extend(within.map(|a| folder.join(a)));
    }
    // Backwards, a folder comes before the one it is in.
    folders
        .iter()
        .rev()
        .try_for_each(|inner| remove_empty_dir(inner))
}

/// Takes `caller`'s staged folders away: the seat it was pinned for has been replaced.
pub fn unstage(dirs: &Dirs, caller: &str) {
    for base in [FOLDER, AGY_FOLDER] {
        let _ = brain_platform::fs::remove_any(&dirs.data.join(staged(base, Some(caller))));
    }
}

/// The folder an earlier release wrote its one Claude Code plugin to, which a caller's own is
/// inside.
pub fn shared_folder(dirs: &Dirs) -> PathBuf {
    dirs.data.join(FOLDER)
}

/// Whether an earlier release's shared Claude Code plugin is still the one in use: hooks that
/// carry no caller. While floors are off no caller has a folder of its own, so the plugin's
/// folder says it, and one only partly staged is put right.
pub fn legacy_written(dirs: &Dirs) -> bool {
    shared(dirs, FOLDER)
}

/// Whether an earlier release's shared Antigravity plugin is still the one in use.
pub fn legacy_written_antigravity(dirs: &Dirs) -> bool {
    shared(dirs, AGY_FOLDER)
}

fn shared(dirs: &Dirs, base: &str) -> bool {
    let folder = dirs.data.join(base);
    if floors_enabled() {
        folder.join("brain").is_dir()
    } else {
        folder.is_dir()
    }
}

/// Whether `brain connect antigravity` has staged the plugin.
pub fn written_antigravity(dirs: &Dirs) -> bool {
    dirs.data.join(AGY_FOLDER).is_dir()
}

/// Whether either plugin has been written.
pub fn any_written(dirs: &Dirs) -> bool {
    written(dirs) || written_antigravity(dirs)
}

/// Where `agy plugin install` puts brain's plugin.
pub fn agy_installed(home: &Path) -> PathBuf {
    home.join(".gemini/config/plugins/brain")
}

/// Whether Antigravity has brain's hooks installed and not switched off, for the home this
/// process runs in.
pub fn installed_antigravity() -> bool {
    std::env::home_dir().is_some_and(|home| installed_antigravity_in(&home))
}

pub fn installed_antigravity_in(home: &Path) -> bool {
    let off = std::fs::read(home.join(".gemini/config/config.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .is_some_and(|c| c["plugins"]["brain"]["enabled"] == false);
    agy_installed(home).join("hooks.json").is_file() && !off
}

/// Whether `brain connect claude-code` has written the plugin.
pub fn written(dirs: &Dirs) -> bool {
    dirs.data.join(FOLDER).is_dir()
}

/// Brings every plugin written before up to this release: the shared folder an earlier release
/// wrote as it was, and each live caller's own folder again from the id the store keeps. A revoked
/// caller's folder is left alone. Writes nothing where none was written.
pub fn refresh(dirs: &Dirs) -> anyhow::Result<()> {
    if !any_written(dirs) {
        return Ok(());
    }
    let exe = connect::installed(dirs)?;
    // A store not made yet holds no callers; one that cannot be read leaves their folders as they
    // were, which is said, since their hooks stay as they were too.
    // While floors are off no caller was ever pinned, so the store is not even read.
    let rows = if floors_enabled() {
        brain_index::store::Store::open(&dirs.data)
            .and_then(|store| store.callers())
            .unwrap_or_else(|e| {
                if !e.is::<brain_index::store::Updating>() {
                    eprintln!(
                        "{}",
                        crate::out::terminal(&format!(
                            "brain: could not read the connected callers, so their plugin folders were not refreshed: {e:#}"
                        ))
                    );
                }
                Vec::new()
            })
    } else {
        Vec::new()
    };
    let live: Vec<String> = rows
        .into_iter()
        .filter(|row| !row.revoked)
        .map(|row| row.id)
        .collect();
    if legacy_written(dirs) {
        write(dirs, &exe, None)?;
    }
    for id in &live {
        if dirs.data.join(staged(FOLDER, Some(id))).is_dir() {
            write(dirs, &exe, Some(id))?;
        }
    }
    if legacy_written_antigravity(dirs) {
        let staged = write_antigravity(dirs, &exe, None)?;
        reinstall_antigravity(&staged);
    }
    for id in &live {
        if dirs.data.join(staged(AGY_FOLDER, Some(id))).is_dir() {
            let staged = write_antigravity(dirs, &exe, Some(id))?;
            reinstall_antigravity(&staged);
        }
    }
    Ok(())
}

/// Has Antigravity take the staged plugin, when it holds a brain plugin that differs. A copy
/// that already matches costs no process, since the daemon does this at every start; one that
/// does not is given a few seconds, since nothing may wait on an editor.
fn reinstall_antigravity(staged: &Path) {
    let Some(home) = std::env::home_dir() else {
        return;
    };
    let installed = agy_installed(&home);
    let same = ["plugin.json", "hooks.json", "skills/brain/SKILL.md"]
        .iter()
        .all(|rel| {
            matches!(
                (std::fs::read(staged.join(rel)), std::fs::read(installed.join(rel))),
                (Ok(a), Ok(b)) if a == b
            )
        });
    let Some(agy) = connect::find_agy(Some(&home)).filter(|_| !same) else {
        return;
    };
    let mut list = Command::new(&agy);
    list.args(["plugin", "list", "--json"]);
    let listed = bounded(list)
        .filter(|(status, _)| status.success())
        .is_some_and(|(_, out)| {
            serde_json::from_slice::<Vec<serde_json::Value>>(&out)
                .is_ok_and(|all| all.iter().any(|p| p["name"] == "brain"))
        });
    if listed {
        let mut install = Command::new(&agy);
        install.args(["plugin", "install"]).arg(staged);
        bounded(install);
    }
}

/// `command`'s exit and what it printed, or nothing when it did not finish in time and was
/// killed.
fn bounded(mut command: Command) -> Option<(ExitStatus, Vec<u8>)> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let read = std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = stdout.read_to_end(&mut out);
        out
    });
    let end =
        Instant::now() + test_ms("BRAIN_TEST_AGY_TIMEOUT_MS").unwrap_or(Duration::from_secs(5));
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some((status, read.join().ok()?)),
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What either writes goes, a caller's own folder too; a file of the person's stays.
    #[test]
    fn unwrite_takes_away_all_that_write_makes() {
        let home = tempfile::tempdir().unwrap();
        let dirs = Dirs::from_home(home.path());
        let exe = Path::new("/brain");
        let folder = write(&dirs, exe, None).unwrap();
        let own = write(&dirs, exe, Some("c1")).unwrap();
        assert!(within(&folder, &folder) && within(&own, &folder));
        assert!(!within(&folder.join("mine"), &folder));
        unwrite(&folder).unwrap();
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);

        write_antigravity(&dirs, exe, None).unwrap();
        write_antigravity(&dirs, exe, Some("c1")).unwrap();
        let folder = dirs.data.join(AGY_FOLDER);
        write_atomic(&folder, Path::new("brain/mine"), b"mine", Privacy::Normal).unwrap();
        unwrite_antigravity(&folder).unwrap();
        let left: Vec<_> = std::fs::read_dir(&folder)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left, ["brain"]);
        assert!(folder.join("brain/mine").exists());
    }

    #[test]
    fn a_command_file_names_the_exe_as_it_is() {
        let home = tempfile::tempdir().unwrap();
        let folder = write(
            &Dirs::from_home(home.path()),
            Path::new("/a\\b/brain"),
            None,
        )
        .unwrap();
        let read = |rel: &str| std::fs::read_to_string(folder.join(rel)).unwrap();
        let setup = read("brain/commands/setup.md");
        assert!(setup.contains(r"'/a\b/brain' setup"), "{setup}");
        let hooks: serde_json::Value =
            serde_json::from_str(&read("brain/hooks/hooks.json")).unwrap();
        let command = hooks["hooks"]["SessionStart"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap();
        assert!(command.contains(r"'/a\b/brain'"), "{command}");
    }

    #[test]
    fn a_windows_path_with_a_typographic_single_quote_is_refused() {
        for quote in ['\u{2018}', '\u{2019}', '\u{201A}', '\u{201B}'] {
            let path = format!("C:\\Users\\O{quote}Brien\\brain.exe");
            let said = quotable_in(Path::new(&path), true).unwrap_err().to_string();
            assert!(
                said.contains(&format!(
                    "a typographic single quote (U+{:04X})",
                    quote as u32
                )),
                "{said}"
            );
            assert!(quotable_in(Path::new(&path), false).is_ok(), "{quote}");
        }
        let said = quotable_in(Path::new("/Users/o'brien/brain"), false)
            .unwrap_err()
            .to_string();
        assert!(said.contains("holds a single quote,"), "{said}");
        assert!(quotable_in(Path::new(r"C:\Users\o'brien\brain.exe"), true).is_err());
        assert!(quotable_in(Path::new(r"C:\Users\Ana Lee\brain.exe"), true).is_ok());
    }
}
