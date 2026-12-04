//! `brain share`: the folder a person asks to share. A request grants nothing: the daemon asks
//! them in a window, and only their yes does.

use std::fs;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, bail};
use brain_index::files::WRITER_LOCK;
use brain_index::store::Store;
use brain_note::sharing::named_private;
use brain_note::{Vault, under};
use brain_platform::dialog;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Lock, Privacy, file_id, is_link, remove, write_atomic};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

pub const REQUESTS: &str = "requests";
pub const REQUEST: &str = "share.json";
/// The store's key for what the last window did.
pub const RESULT: &str = "share.result";

#[derive(Debug, Serialize, Deserialize)]
pub struct Request {
    /// The folder, relative to the vault root, as `resolve` spells it.
    pub folder: String,
    pub at: Timestamp,
}

pub enum Asked {
    Requested,
    NoDaemon,
    NotMacos,
}

/// The folder `typed` names, relative to the vault root, spelled as the disk spells it and
/// `/`-separated; the empty string is the whole vault. Refused when it is not a folder of the
/// vault reached without a link, or one that is never shared: `save` is the save folder.
pub fn resolve(vault: &Vault, save: &Path, typed: &str) -> anyhow::Result<String> {
    let outside = || format!("{typed:?} is not inside your notes folder");
    let root = fs::canonicalize(&vault.root)?;
    let given = Path::new(typed);
    let rel = if given.is_absolute() {
        // However the vault's folder is spelled on the way in, the shortest such way.
        let base = given
            .ancestors()
            .filter(|a| fs::canonicalize(a).is_ok_and(|c| c == root))
            .last()
            .with_context(outside)?;
        given.strip_prefix(base)?
    } else {
        given
    };
    let (mut at, mut spelled) = (root, PathBuf::new());
    for part in rel.components() {
        let name = match part {
            Component::CurDir => continue,
            Component::Normal(name) => name,
            _ => bail!(outside()),
        };
        let next = at.join(name);
        let not_a_folder = || format!("{typed:?} is not a folder in your notes");
        let meta = fs::symlink_metadata(&next).with_context(not_a_folder)?;
        if is_link(&next) {
            bail!("{typed:?} is reached through a link, which brain never follows");
        }
        if !meta.is_dir() {
            bail!(not_a_folder());
        }
        // A disk that folds case or normalizes names answers for a spelling it does not hold.
        let mut entries = fs::read_dir(&at)?.filter_map(|e| Some(e.ok()?.file_name()));
        let held = match entries.find(|held| held == name) {
            Some(held) => held,
            None => {
                let wanted = file_id(&next)?.with_context(not_a_folder)?;
                fs::read_dir(&at)?
                    .filter_map(Result::ok)
                    .find(|e| file_id(&e.path()).ok().flatten() == Some(wanted))
                    .with_context(not_a_folder)?
                    .file_name()
            }
        };
        spelled.push(&held);
        at.push(held);
    }
    // Both read a path as a note's, so the folder is asked about as the holder of one.
    let note = spelled.join("note.md");
    if named_private(&note) {
        bail!("{typed:?} is always private: a private or inbox folder is never shared");
    }
    if under(&spelled, save) {
        bail!("{typed:?} is where brain saves what your AI writes, which is never shared");
    }
    Ok(brain_note::rel_key(&spelled))
}

/// Leaves a request for the daemon to ask the person about, replacing any older one.
pub fn ask(dirs: &Dirs, vault: &Vault, typed: &str, now: Timestamp) -> anyhow::Result<Asked> {
    let store = Store::open(&dirs.data)?;
    let save = match store.vault_id(&vault.root)? {
        Some(id) => store.save_folder(&id)?,
        None => vault.layout.inbox.clone(),
    };
    let folder = resolve(vault, &save, typed)?;
    if !dialog::supported() {
        return Ok(Asked::NotMacos);
    }
    if !Lock::is_held(&dirs.data.join(WRITER_LOCK)) {
        return Ok(Asked::NoDaemon);
    }
    let request = serde_json::to_vec(&Request { folder, at: now })?;
    let rel = Path::new(REQUESTS).join(REQUEST);
    write_atomic(&dirs.data, &rel, &request, Privacy::Private)?;
    Ok(Asked::Requested)
}

/// Stops sharing at once, with no window and no daemon, and drops a request still waiting.
pub fn off(dirs: &Dirs, root: &Path, now: Timestamp) -> anyhow::Result<()> {
    let store = Store::open(&dirs.data)?;
    let id = store.vault_id(root)?.with_context(|| {
        format!(
            "brain has no record of the notes folder at {}; run `brain index` first",
            root.display()
        )
    })?;
    store.clear_share(&id, now)?;
    remove(&dirs.data.join(REQUESTS).join(REQUEST))?;
    Ok(())
}
