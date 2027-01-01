//! Script plugins: one script run inside brain, which reaches notes and the work list only by
//! what brain hands it. Programs a person installs are `extension`.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail, ensure};
use brain_index::store::Store;
use brain_note::Vault;
use brain_platform::dialog;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{archive, is_folder};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::{daemon, extension, share};

mod manifest;
// Nothing calls it until the run is in.
#[allow(dead_code)]
mod notes;

pub use manifest::Loaded;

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
}

/// The plugin installed as `name`, as its files are now.
pub fn named(dirs: &Dirs, vault: &Vault, name: &str) -> anyhow::Result<Loaded> {
    ensure!(extension::plain(name), "{name:?} is not a plugin's name");
    let store = Store::open(&dirs.data)?;
    let save = match store.vault_id(&vault.root)? {
        Some(id) => store.save_folder(&id)?,
        None => vault.layout.inbox.clone(),
    };
    let folder = extension::home(dirs, name);
    ensure!(is_folder(&folder), "there is no plugin named {name:?}");
    manifest::load(vault, &save, &folder)
}

/// What the store keeps of a yes: the notes folder it was given for and the files it was given to.
pub fn yes(vault_id: &str, hash: &str) -> String {
    format!("{vault_id} {hash}")
}

/// Whether the person said yes to this plugin as it is, over this notes folder.
#[allow(dead_code)] // Nothing runs a plugin yet.
pub fn approved(dirs: &Dirs, vault: &Vault, loaded: &Loaded) -> anyhow::Result<bool> {
    let store = Store::open(&dirs.data)?;
    let Some(id) = store.vault_id(&vault.root)? else {
        return Ok(false);
    };
    Ok(store.plugin_yes(&loaded.name)? == Some(yes(&id, &loaded.hash)))
}

/// The folders under `plugins/` that hold a manifest.
#[allow(dead_code)] // The tool that lists them is not in yet.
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

/// Takes back the yes and moves the plugin's folder out of the way.
#[allow(dead_code)] // The tool that removes one is not in yet.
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

/// Leaves a request for the daemon to ask the person about, replacing any older one.
#[allow(dead_code)] // The tool that asks is not in yet.
pub fn ask(
    dirs: &Dirs,
    vault: &Vault,
    name: &str,
    now: Timestamp,
    no_daemon: impl FnOnce() -> String,
) -> anyhow::Result<()> {
    let loaded = named(dirs, vault, name)?;
    ensure!(
        dialog::supported(),
        "windows are macOS only at first, so no plugin can be turned on here yet"
    );
    if !daemon::running(dirs) {
        bail!(no_daemon());
    }
    let request = Request {
        vault: vault.root.clone(),
        name: loaded.name,
        hash: loaded.hash,
        at: now,
    };
    share::leave(dirs, &share::PLUGIN, &request)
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
    let text =
        format!("{title}\n\nIt can read {reads}{adds}. It cannot reach the network or your files.");
    (title, text, "Turn on")
}
