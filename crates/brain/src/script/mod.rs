//! Script plugins: one script run inside brain. Programs a person installs are `extension`.
//!
//! A plugin is `plugin.toml` and `main.js` in `plugins/<name>/`. It reaches notes and the work list
//! only by the two calls brain hands it, and reads nothing a model is held from. The yes is over the
//! notes folder and a hash of both files, written by the daemon alone after its window. A run is
//! `brain plugin-host`, its own process, which the caller kills at a deadline. `steps` alone writes
//! steps and the run's state, which holds hashes of refs, never a note's words. Notes count as read
//! only after a run with nothing failed, refused or over the cap. A step is the person's once added.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail, ensure};
use brain_index::store::Store;
use brain_note::Vault;
use brain_platform::dialog;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Lock, archive, is_folder};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::{daemon, extension, share};

pub mod host;
mod manifest;
mod notes;
mod steps;

pub use manifest::Loaded;

/// How to write a plugin, as an agent reads it.
const GUIDE: &str = include_str!("../../../../docs/plugins.md");
/// The list is kept to a reply's size.
const MOST_LISTED: usize = 20;
const LONGEST_WHY: usize = 300;

/// Where a removed plugin's folder goes, in brain's data folder.
const REMOVED: &str = "plugins-removed";

#[derive(Debug, Serialize, Deserialize)]
pub struct Request {
    /// The notes folder it was asked about.
    pub vault: PathBuf,
    pub name: String,
    /// The hash of the files it was asked about.
    pub hash: String,
    pub at: Timestamp,
}

impl share::Dated for Request {
    fn at(&self) -> Timestamp {
        self.at
    }

    fn subject(&self) -> Option<String> {
        Some(named_as(&self.name))
    }
}

/// How a plugin is named where its request fails.
pub fn named_as(name: &str) -> String {
    format!("the plugin {name:?}")
}

/// The plugin installed as `name`, as its files are now.
pub fn named(dirs: &Dirs, vault: &Vault, name: &str) -> anyhow::Result<Loaded> {
    ensure!(extension::plain(name), "{name:?} is not a plugin's name");
    let save = share::save_folder(&Store::open(&dirs.data)?, vault)?;
    let folder = extension::home(dirs, name);
    ensure!(is_folder(&folder), "there is no plugin named {name:?}");
    manifest::load(vault, &save, &folder)
}

/// What the store keeps of a yes: the notes folder it was given for and the files it was given to.
pub fn yes(vault_id: &str, hash: &str) -> String {
    format!("{vault_id} {hash}")
}

/// Whether the person said yes to this plugin as it is, over this notes folder.
pub fn approved(dirs: &Dirs, vault: &Vault, loaded: &Loaded) -> anyhow::Result<bool> {
    let store = Store::open(&dirs.data)?;
    let Some(id) = store.vault_id(&vault.root)? else {
        return Ok(false);
    };
    Ok(store.plugin_yes(&loaded.name)? == Some(yes(&id, &loaded.hash)))
}

/// The folders under `plugins/` that hold a manifest.
pub fn list(dirs: &Dirs) -> anyhow::Result<Vec<String>> {
    let entries = match fs::read_dir(dirs.data.join("plugins")) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry?;
        if let Ok(name) = entry.file_name().into_string()
            && extension::plain(&name)
            && entry.path().join(manifest::MANIFEST).is_file()
        {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

/// What an agent is told of plugins: where they go, which are installed and on, what the last
/// window came to, and how to write one.
pub fn report(dirs: &Dirs, vault: &Vault) -> anyhow::Result<String> {
    let short = |why: &str| why.chars().take(LONGEST_WHY).collect::<String>();
    let names = list(dirs)?;
    let mut said = format!(
        "Plugins go in {}{}.\n",
        dirs.data.join("plugins").display(),
        std::path::MAIN_SEPARATOR
    );
    if names.is_empty() {
        said.push_str("None is installed.\n");
    }
    for name in names.iter().take(MOST_LISTED) {
        let state = match named(dirs, vault, name).and_then(|p| approved(dirs, vault, &p)) {
            Ok(true) => "on".to_string(),
            Ok(false) => "off: not turned on, or changed since".to_string(),
            Err(e) => format!("cannot be used: {}", short(&format!("{e:#}"))),
        };
        writeln!(said, "{name}: {state}")?;
    }
    if names.len() > MOST_LISTED {
        writeln!(said, "and {} more", names.len() - MOST_LISTED)?;
    }
    // The last answer is not this one's, while one is waiting.
    if waiting(dirs)? {
        said.push_str("A plugin is waiting for their answer.\n");
    } else if let Some(last) = Store::open(&dirs.data)?.meta(share::PLUGIN.result)? {
        writeln!(said, "The last window: {}", short(&last))?;
    }
    said.push('\n');
    said.push_str(GUIDE);
    Ok(said)
}

/// Takes back the yes and moves the plugin's folder out of the way.
pub fn remove(dirs: &Dirs, name: &str) -> anyhow::Result<()> {
    ensure!(
        list(dirs)?.iter().any(|held| held == name),
        "there is no plugin named {name:?}"
    );
    Store::open(&dirs.data)?.revoke_plugin(name)?;
    let rel = Path::new("plugins").join(name);
    archive(&dirs.data, &rel, Path::new(REMOVED)).context("moving the plugin away")?;
    Ok(())
}

/// Leaves a request for the daemon to ask the person about, one at a time. False where the plugin
/// is on as it is, since a no there would change nothing.
pub fn ask(
    dirs: &Dirs,
    vault: &Vault,
    name: &str,
    now: Timestamp,
    no_daemon: impl FnOnce() -> String,
) -> anyhow::Result<bool> {
    let loaded = named(dirs, vault, name)?;
    if approved(dirs, vault, &loaded)? {
        return Ok(false);
    }
    ensure!(
        dialog::supported(),
        "windows are macOS only at first, so no plugin can be turned on here yet"
    );
    if !daemon::running(dirs) {
        bail!(no_daemon());
    }
    // A second request would replace the first with no word to anyone. Locked, since two tools can
    // ask at once.
    let busy = "brain is already asking them about a plugin; wait for their answer";
    let _lock = Lock::try_acquire(&dirs.data.join("plugin-ask.lock"))?.context(busy)?;
    ensure!(!waiting(dirs)?, "{busy}");
    let request = Request {
        vault: vault.root.clone(),
        name: loaded.name,
        hash: loaded.hash,
        at: now,
    };
    share::leave(dirs, &share::PLUGIN, &request)?;
    Ok(true)
}

/// Whether a plugin has been asked about and not answered yet.
fn waiting(dirs: &Dirs) -> anyhow::Result<bool> {
    let open = Store::open(&dirs.data)?.meta(share::PLUGIN.open)?;
    Ok(share::waiting(dirs, &share::PLUGIN) || open.is_some_and(|open| !open.is_empty()))
}

/// The title, text and button of the window asking to turn `loaded` on.
pub fn window(loaded: &Loaded) -> (String, String, &'static str) {
    // Quoted and escaped: a folder's name is not the window's words.
    let folders: Vec<String> = loaded.reads.iter().map(|f| format!("{f:?}")).collect();
    let reads = match folders.as_slice() {
        [] => "no notes".to_string(),
        some => format!("the notes in {}", some.join(", ")),
    };
    let adds = if loaded.adds {
        " and add steps to your work list"
    } else {
        ""
    };
    let title = format!("Turn on the plugin {:?}?", loaded.name);
    let left = match loaded.reads.is_empty() {
        true => "",
        false => " Private and inbox folders are left out.",
    };
    let text = format!(
        "{title}\n\nIt can read {reads}{adds}.{left} It cannot reach the network or your files."
    );
    (title, text, "Turn on")
}
