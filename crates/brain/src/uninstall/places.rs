//! The folders Claude Code and Codex keep their settings in, for `brain uninstall`. Each tool sees
//! one folder a run, the one its variable names, and the shell `brain connect` ran in may have
//! named another than this one does.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use brain_index::store::{Store, Updating};
use brain_note::floor::floors_enabled;
use brain_platform::dirs::Dirs;
use brain_platform::process::posix_word;

use super::say;
use crate::plugin;
use crate::setup::resolved;

const CLAUDE: &str = "CLAUDE_CONFIG_DIR";
const CODEX: &str = "CODEX_HOME";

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
        if self.named {
            let folder = posix_word(&self.folder.to_string_lossy());
            format!("{}={folder} {program}", self.variable)
        } else if given(self.variable).is_some() {
            format!("env -u {} {program}", self.variable)
        } else {
            program.to_string()
        }
    }

    fn is(&self, folder: &Path) -> bool {
        resolved(&self.folder) == resolved(folder)
    }
}

/// The folder `variable` names in this shell.
fn given(variable: &str) -> Option<PathBuf> {
    std::env::var_os(variable)
        .filter(|folder| !folder.is_empty())
        .map(PathBuf::from)
}

/// The one this shell names, the default, those brain has on record, and those beside the default
/// that name this install.
pub(super) fn claude(dirs: &Dirs, home: &Path) -> Vec<Place> {
    let place = |folder, named| Place {
        folder,
        variable: CLAUDE,
        named,
    };
    let default = home.join(".claude");
    let given = given(CLAUDE);
    let mut places = Vec::new();
    // Asking Claude Code about a folder it never used makes one.
    if given.is_none() || home.join(".claude.json").exists() {
        places.push(place(default.clone(), false));
    }
    places.extend(given.map(|folder| place(folder, true)));
    let kept = [".claude.json", "plugins/known_marketplaces.json"];
    for folder in on_record(dirs, "claude-code")
        .into_iter()
        .chain(beside(&default, &kept, dirs))
    {
        let only_default =
            resolved(&folder) == resolved(&default) && !folder.join(kept[0]).exists();
        if !only_default && !places.iter().any(|p| p.named && p.is(&folder)) {
            places.push(place(folder, true));
        }
    }
    places
}

/// As `claude`, for Codex, which takes its default folder for the same one however it is told.
pub(super) fn codex(dirs: &Dirs, home: &Path) -> Vec<Place> {
    let place = |folder, named| Place {
        folder,
        variable: CODEX,
        named,
    };
    let default = home.join(".codex");
    let given = given(CODEX);
    let mut places = Vec::new();
    if given.is_none() || default.is_dir() {
        places.push(place(default.clone(), false));
    }
    let kept = ["config.toml", "hooks.json"];
    for folder in given
        .into_iter()
        .chain(on_record(dirs, "codex"))
        .chain(beside(&default, &kept, dirs))
    {
        if !places.iter().any(|p| p.is(&folder)) {
            places.push(place(folder, true));
        }
    }
    places
}

/// The folders that are still there of the callers `brain connect` pinned. A revoked one counts:
/// revoking takes nothing out of the tool.
fn on_record(dirs: &Dirs, tool: &str) -> Vec<PathBuf> {
    // While floors are off no caller was ever pinned.
    if !floors_enabled() {
        return Vec::new();
    }
    let rows = Store::open_current(&dirs.data, Duration::from_secs(5))
        .and_then(|store| store.callers())
        .unwrap_or_else(|e| {
            if !e.is::<Updating>() {
                say(&format!(
                    "brain could not read which folders it was connected in: {e:#}"
                ));
            }
            Vec::new()
        });
    rows.into_iter()
        .filter(|row| row.tool == tool)
        .filter_map(|row| row.config_dir.map(PathBuf::from))
        .filter(|folder| folder.is_dir())
        .collect()
}

/// `default` and the folders beside it whose names start with its own, as `~/.claude-work` does,
/// where one of the `kept` files names this install. What the tool then says decides whose it is.
fn beside(default: &Path, kept: &[&str], dirs: &Dirs) -> Vec<PathBuf> {
    let (Some(home), Some(name)) = (default.parent(), default.file_name()) else {
        return Vec::new();
    };
    let ours: Vec<String> = [dirs.bin.clone(), plugin::shared_folder(dirs)]
        .iter()
        .flat_map(|folder| [folder.clone(), resolved(folder)])
        .map(|folder| folder.to_string_lossy().into_owned())
        .collect();
    let names_it = |folder: &Path| {
        kept.iter().any(|file| {
            std::fs::read(folder.join(file)).is_ok_and(|text| {
                let text = String::from_utf8_lossy(&text);
                ours.iter().any(|folder| text.contains(folder))
            })
        })
    };
    let mut found: Vec<PathBuf> = std::fs::read_dir(home)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            let starts = entry.file_name().into_encoded_bytes();
            starts.starts_with(name.as_encoded_bytes())
        })
        .map(|entry| entry.path())
        .filter(|folder| names_it(folder))
        .collect();
    found.sort();
    found
}
