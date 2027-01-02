//! The folders Claude Code and Codex keep their settings in, for `brain uninstall`. Each tool sees
//! one folder a run, the one its variable names, and the shell `brain connect` ran in may have
//! named another than this one does.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::Context;
use brain_index::callers::CallerRow;
use brain_index::store::{Store, Updating};
use brain_note::floor::floors_enabled;
use brain_platform::dirs::Dirs;
use brain_platform::process::{posix_word, shell_word};

use super::say;
use crate::plugin;
use crate::setup::resolved;

const CLAUDE: &str = "CLAUDE_CONFIG_DIR";
const CODEX: &str = "CODEX_HOME";

/// The files in a folder of each tool's that name the brain connected there.
const CLAUDE_KEPT: [&str; 2] = [".claude.json", "plugins/known_marketplaces.json"];
const CODEX_KEPT: [&str; 2] = ["config.toml", "hooks.json"];

/// One folder of a tool's, and how the tool is told of it.
pub(super) struct Place {
    pub folder: PathBuf,
    variable: &'static str,
    /// Whether the variable names it. Claude Code keeps its servers beside `~/.claude` when the
    /// variable is unset, and inside it when the variable names it.
    named: bool,
}

impl Place {
    /// Has `command` see this folder, whatever this shell says.
    pub fn tell(&self, command: &mut Command) {
        if self.named {
            command.env(self.variable, &self.folder);
        } else {
            command.env_remove(self.variable);
        }
    }

    /// `tool`, with the folder where it is not the tool's own default.
    pub fn of(&self, tool: &str) -> String {
        if self.named {
            format!("{tool} in {}", self.folder.display())
        } else {
            tool.to_string()
        }
    }

    /// `program` as a person types it so that it sees this folder.
    pub fn typed(&self, program: &str) -> String {
        let program = shell_word(program);
        if self.named {
            let folder = posix_word(&self.folder.to_string_lossy());
            format!("{}={folder} {program}", self.variable)
        } else if set(self.variable).is_some() {
            format!("env -u {} {program}", self.variable)
        } else {
            program
        }
    }

    fn is(&self, folder: &Path) -> bool {
        resolved(&self.folder) == resolved(folder)
    }
}

/// `places` by folder: Claude Code keeps two sets of servers and one of plugins for its default
/// one, so that can be there twice.
pub(super) fn by_folder(places: &[Place]) -> Vec<Vec<&Place>> {
    let mut folders: Vec<Vec<&Place>> = Vec::new();
    for place in places {
        match folders.iter_mut().find(|same| same[0].is(&place.folder)) {
            Some(same) => same.push(place),
            None => folders.push(vec![place]),
        }
    }
    folders
}

/// What `variable` says in this shell.
fn set(variable: &str) -> Option<OsString> {
    std::env::var_os(variable).filter(|folder| !folder.is_empty())
}

/// The folder `variable` names in this shell, in full: a tool is asked from `/`, where a relative
/// one is another folder.
fn given(variable: &str) -> anyhow::Result<Option<PathBuf>> {
    set(variable)
        .map(std::path::absolute)
        .transpose()
        .with_context(|| format!("{variable} names no folder brain can find; give it in full"))
}

/// Claude Code's folders, then Codex's.
pub(super) fn all(dirs: &Dirs, home: &Path) -> anyhow::Result<[Vec<Place>; 2]> {
    // Read once for both: a store that cannot be read is waited for, and said.
    let pinned = pinned(dirs);
    Ok([claude(dirs, home, &pinned)?, codex(dirs, home, &pinned)?])
}

/// The one this shell names, the default, those brain has on record, and those beside the default
/// that name this install.
fn claude(dirs: &Dirs, home: &Path, pinned: &[CallerRow]) -> anyhow::Result<Vec<Place>> {
    let place = |folder, named| Place {
        folder,
        variable: CLAUDE,
        named,
    };
    let default = home.join(".claude");
    let given = given(CLAUDE)?;
    let mut places = Vec::new();
    // Asking Claude Code about a folder it never used makes one.
    if given.is_none() || home.join(".claude.json").exists() {
        places.push(place(default.clone(), false));
    }
    places.extend(given.map(|folder| place(folder, true)));
    for folder in
        on_record(pinned, "claude-code")
            .into_iter()
            .chain(beside(&default, &CLAUDE_KEPT, dirs))
    {
        // With no servers of its own in it, the folder is the default's, whose plugins it holds.
        let only_default =
            resolved(&folder) == resolved(&default) && !folder.join(CLAUDE_KEPT[0]).exists();
        if !places
            .iter()
            .any(|p| (p.named || only_default) && p.is(&folder))
        {
            places.push(place(folder, !only_default));
        }
    }
    Ok(places)
}

/// As `claude`, for Codex, which takes its default folder for the same one however it is told.
fn codex(dirs: &Dirs, home: &Path, pinned: &[CallerRow]) -> anyhow::Result<Vec<Place>> {
    let place = |folder, named| Place {
        folder,
        variable: CODEX,
        named,
    };
    let default = home.join(".codex");
    let given = given(CODEX)?;
    let mut places = Vec::new();
    if given.is_none() || default.is_dir() {
        places.push(place(default.clone(), false));
    }
    for folder in given
        .into_iter()
        .chain(on_record(pinned, "codex"))
        .chain(beside(&default, &CODEX_KEPT, dirs))
    {
        if !places.iter().any(|p| p.is(&folder)) {
            places.push(place(folder, true));
        }
    }
    Ok(places)
}

/// The folders beside the defaults that name this install but look like a person's copy of one,
/// as `~/.claude.bak` does, and are not among `places`. They are left as they are, and said.
pub(super) fn copies(dirs: &Dirs, home: &Path, places: [&[Place]; 2]) -> Vec<PathBuf> {
    [(".claude", CLAUDE_KEPT), (".codex", CODEX_KEPT)]
        .iter()
        .flat_map(|(default, kept)| {
            siblings(&home.join(default))
                .into_iter()
                .filter(|(_, copy)| *copy)
                .map(|(folder, _)| folder)
                .filter(|folder| names_install(folder, kept, dirs))
        })
        .filter(|folder| !places.iter().copied().flatten().any(|p| p.is(folder)))
        .collect()
}

/// The other Codex folders, of `places` and beside the default, whose AGENTS.md is the very file
/// `at` has, as a link makes it, each with whether it is one brain knows only by its files: its
/// name says it is a copy, so no tool may run on it, and they do not name this install. A copy
/// whose files do is left out: it gives the block up with the rest.
pub(super) fn sharing_agents(
    dirs: &Dirs,
    home: &Path,
    places: &[Place],
    at: &Place,
) -> Vec<(Place, bool)> {
    let file = |folder: &Path| folder.join("AGENTS.md").canonicalize().ok();
    let Some(shared) = file(&at.folder) else {
        return Vec::new();
    };
    // One of `places` is asked about whatever its name says, so those come first.
    let listed = places.iter().map(|p| (p.folder.clone(), false));
    let mut found: Vec<(Place, bool)> = Vec::new();
    for (folder, copy) in listed.chain(siblings(&home.join(".codex"))) {
        if !at.is(&folder)
            && !found.iter().any(|(p, _)| p.is(&folder))
            && file(&folder).as_ref() == Some(&shared)
            && !(copy && names_install(&folder, &CODEX_KEPT, dirs))
        {
            let place = Place {
                folder,
                variable: CODEX,
                named: true,
            };
            found.push((place, copy));
        }
    }
    found
}

/// The callers `brain connect` pinned.
fn pinned(dirs: &Dirs) -> Vec<CallerRow> {
    // While floors are off no caller was ever pinned.
    if !floors_enabled() {
        return Vec::new();
    }
    Store::open_current(&dirs.data, Duration::from_secs(5))
        .and_then(|store| store.callers())
        .unwrap_or_else(|e| {
            if !e.is::<Updating>() {
                say(&format!(
                    "brain could not read which folders it was connected in: {e:#}"
                ));
            }
            Vec::new()
        })
}

/// The folders that are still there of the callers in `pinned`. A revoked one counts: revoking
/// takes nothing out of the tool.
fn on_record(pinned: &[CallerRow], tool: &str) -> Vec<PathBuf> {
    pinned
        .iter()
        .filter(|row| row.tool == tool)
        .filter_map(|row| row.config_dir.as_ref().map(PathBuf::from))
        .filter(|folder| folder.is_dir())
        .collect()
}

/// `default` and the folders beside it whose names start with its own, as `~/.claude-work` does,
/// where one of the `kept` files names this install. What the tool then says decides whose it is.
/// One that looks like a copy is left out: it is the person's, and no tool may run on it.
fn beside(default: &Path, kept: &[&str], dirs: &Dirs) -> Vec<PathBuf> {
    siblings(default)
        .into_iter()
        .filter(|(folder, copy)| !copy && names_install(folder, kept, dirs))
        .map(|(folder, _)| folder)
        .collect()
}

/// `default` and everything beside it whose name starts with its own, in order, each with whether
/// it looks like a copy.
fn siblings(default: &Path) -> Vec<(PathBuf, bool)> {
    let name = default.file_name().unwrap_or_default().as_encoded_bytes();
    let mut found: Vec<(PathBuf, bool)> = default
        .parent()
        .and_then(|home| std::fs::read_dir(home).ok())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let own = entry.file_name();
            let more = own.as_encoded_bytes().strip_prefix(name)?;
            Some((entry.path(), is_copy(&String::from_utf8_lossy(more))))
        })
        .collect();
    found.sort();
    found
}

/// Whether `more`, what a folder's name has after its tool's own, says it is a copy: a word for
/// one, a date, or the `~` an editor adds.
fn is_copy(more: &str) -> bool {
    more.ends_with('~')
        || more
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .any(|word| {
                let digits = |text: &str| text.bytes().all(|b| b.is_ascii_digit());
                (word.len() >= 4 && digits(word))
                    || matches!(
                        word.trim_end_matches(|c: char| c.is_ascii_digit()),
                        "bak" | "backup" | "backups" | "old" | "orig" | "copy" | "saved"
                    )
            })
}

/// Whether a file of Codex's in `folder` names this install.
pub(super) fn codex_names_install(folder: &Path, dirs: &Dirs) -> bool {
    names_install(folder, &CODEX_KEPT, dirs)
}

/// Whether one of the `kept` files in `folder` names this install.
fn names_install(folder: &Path, kept: &[&str], dirs: &Dirs) -> bool {
    let ours = [dirs.bin.clone(), plugin::shared_folder(dirs)];
    let ours: Vec<String> = ours
        .iter()
        .flat_map(|folder| [folder.clone(), resolved(folder)])
        .map(|folder| folder.to_string_lossy().into_owned())
        .collect();
    kept.iter().any(|file| {
        std::fs::read(folder.join(file)).is_ok_and(|text| {
            let text = String::from_utf8_lossy(&text);
            ours.iter().any(|folder| text.contains(folder))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::is_copy;

    #[test]
    fn a_copy_is_known_by_its_name_and_an_account_is_not_one() {
        for more in [
            ".bak",
            "-bak2",
            "-backup",
            ".old",
            " copy",
            " copy 2",
            ".orig",
            "-2026-12-01",
            ".20261201",
            "-work-backup",
            "~",
        ] {
            assert!(is_copy(more), "{more}");
        }
        for more in [
            "",
            "-work",
            "2",
            "-2",
            "_home",
            ".work",
            "-oldham",
            "-copywriting",
        ] {
            assert!(!is_copy(more), "{more}");
        }
    }
}
