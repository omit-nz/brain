//! `brain share`: the folder a person asks to share. A request grants nothing: the daemon asks
//! them in a window, and only their yes does.

use brain_platform::fs::is_folder;
use std::ffi::{OsStr, OsString};
use std::path::{Component, Path, PathBuf};
use std::{fs, io};

use anyhow::{Context, bail, ensure};
use brain_index::Index;
use brain_index::store::Store;
use brain_note::floor::floors_enabled;
use brain_note::sharing::named_private;
use brain_note::{Vault, under};
use brain_platform::dialog;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{
    Privacy, file_id, is_link, remove, remove_any, rename_within, write_atomic,
};
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};

use crate::callers::Asker;
use crate::daemon;
use crate::import::wait_at_gate;

pub const REQUESTS: &str = "requests";
pub const REQUEST: &str = "share.json";
/// A request the daemon is reading.
const TAKING: &str = "share.taking";
/// How old a request can be and still open a window.
const STALE: SignedDuration = SignedDuration::from_mins(10);
/// The store's key for what the last window did.
pub const RESULT: &str = "share.result";
/// The store's key that is not empty while a window waits for its answer.
pub const OPEN: &str = "share.open";
/// What `RESULT` starts with when the last window did not work.
const FAILED: &str = "failed: ";
/// What a person is told once their request is left.
pub const ASKED: &str =
    "brain is asking you in a window on your screen; nothing is shared until you say yes";
/// What they are told once sharing is off.
pub const OFF: &str = "nothing is shared";

#[derive(Debug, Serialize, Deserialize)]
pub struct Request {
    /// The notes folder it was asked about.
    pub vault: PathBuf,
    /// The folder, relative to the vault root, as `resolve` spells it.
    pub folder: String,
    pub at: Timestamp,
    /// How often sharing had been turned off when it was asked.
    pub offs: u64,
}

/// The folder `typed` names, relative to the vault root, spelled as the disk spells it and
/// `/`-separated; the empty string is the whole vault. Refused when it is not a folder of the
/// vault reached without a link, or one that is never shared: `save` is the save folder.
pub fn resolve(vault: &Vault, save: &Path, typed: &str) -> anyhow::Result<String> {
    resolve_seen(vault, save, typed, &|_| true)
}

/// `resolve` for one who reads only what `sees` says: anything else is a name the disk does not
/// hold, whatever is there.
fn resolve_seen(
    vault: &Vault,
    save: &Path,
    typed: &str,
    sees: &dyn Fn(&str) -> bool,
) -> anyhow::Result<String> {
    let outside = || format!("{typed:?} is not inside your notes folder");
    ensure!(
        is_folder(&vault.root),
        "your notes folder is not there; nothing is shared"
    );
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
    let not_a_folder = || format!("{typed:?} is not a folder in your notes");
    // In the words and with the cause of a name that is not there.
    let missing = || anyhow::Error::from(io::Error::from_raw_os_error(2)).context(not_a_folder());
    let seen = |rel: &Path| -> anyhow::Result<()> {
        if sees(&brain_note::rel_key(rel)) {
            return Ok(());
        }
        Err(missing())
    };
    let (mut at, mut spelled) = (root, PathBuf::new());
    seen(&spelled)?;
    for part in rel.components() {
        let name = match part {
            Component::CurDir => continue,
            Component::Normal(name) => name,
            _ => bail!(outside()),
        };
        let next = at.join(name);
        // Before the disk is asked about it, so nothing it could answer is told.
        seen(&spelled.join(name))?;
        let meta = fs::symlink_metadata(&next).with_context(not_a_folder)?;
        // Again as the disk spells it, which may fold more than the floor's comparison does, and
        // before anything of what is there is told. Where the disk cannot say, it may be floored.
        let Ok(Some(held)) = held_name(&at, name, &next) else {
            return Err(missing());
        };
        seen(&spelled.join(&held))?;
        if is_link(&next) {
            bail!("{typed:?} is reached through a link, which brain never follows");
        }
        if !meta.is_dir() {
            bail!(not_a_folder());
        }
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

/// The name `at` holds `next` under: a disk that folds case or normalizes names answers for a
/// spelling it does not hold, so `name` may not be it.
fn held_name(at: &Path, name: &OsStr, next: &Path) -> io::Result<Option<OsString>> {
    let mut names = fs::read_dir(at)?.filter_map(|e| Some(e.ok()?.file_name()));
    if let Some(held) = names.find(|held| held == name) {
        return Ok(Some(held));
    }
    let Some(wanted) = file_id(next)? else {
        return Ok(None);
    };
    Ok(fs::read_dir(at)?
        .filter_map(Result::ok)
        .find(|e| file_id(&e.path()).ok().flatten() == Some(wanted))
        .map(|e| e.file_name()))
}

/// The index, answering as `asker`, which says what is floored.
fn floors_for(dirs: &Dirs, vault: &Vault, asker: &Asker) -> anyhow::Result<Index> {
    let index = Index::open(&dirs.data)?;
    index.check(&vault.root)?;
    asker.apply(&index)?;
    Ok(index)
}

/// Leaves a request for the daemon to ask the person about, replacing any older one. With no
/// daemon to show the window it fails with `no_daemon`, which is worded for whoever asked.
pub fn ask(
    dirs: &Dirs,
    vault: &Vault,
    typed: &str,
    now: Timestamp,
    asker: &Asker,
    no_daemon: impl FnOnce() -> String,
) -> anyhow::Result<()> {
    let store = Store::open(&dirs.data)?;
    let save = match store.vault_id(&vault.root)? {
        Some(id) => store.save_folder(&id)?,
        None => vault.layout.inbox.clone(),
    };
    let index = floors_enabled()
        .then(|| floors_for(dirs, vault, asker))
        .transpose()?;
    let folder = resolve_seen(vault, &save, typed, &|rel| {
        index.as_ref().is_none_or(|index| index.sees(rel))
    })?;
    if index.is_some_and(|index| index.is_floored(&folder)) {
        bail!("{typed:?} is under a floor, which is never shared");
    }
    ensure!(
        dialog::can_ask(),
        "windows are macOS only at first, so nothing can be shared here yet"
    );
    if !daemon::running(dirs) {
        bail!(no_daemon());
    }
    let request = serde_json::to_vec(&Request {
        vault: vault.root.clone(),
        folder,
        at: now,
        offs: store.share_offs()?,
    })?;
    let rel = Path::new(REQUESTS).join(REQUEST);
    write_atomic(&dirs.data, &rel, &request, Privacy::Private)?;
    Ok(())
}

/// Whether there is anything for `take` to read or clear away.
pub fn waiting(dirs: &Dirs) -> bool {
    let folder = dirs.data.join(REQUESTS);
    [REQUEST, TAKING]
        .iter()
        .any(|name| fs::symlink_metadata(folder.join(name)).is_ok())
}

/// The waiting request, moved aside before it is read, so one left meanwhile is a new file. It
/// stays moved aside until `done`, so a stop before the window is on record is said next serve as a
/// request lost. An error is a request that opens no window, and is gone.
pub fn take(dirs: &Dirs, now: Timestamp) -> anyhow::Result<Option<Request>> {
    let folder = dirs.data.join(REQUESTS);
    let taken = folder.join(TAKING);
    // Only the daemon takes, one at a time, so one found here is from a daemon that stopped.
    if fs::symlink_metadata(&taken).is_ok() {
        remove_any(&taken)?;
        bail!("a share request was lost when brain stopped; ask again");
    }
    match rename_within(&folder, Path::new(REQUEST), Path::new(TAKING)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        moved => moved?,
    }
    wait_at_gate("BRAIN_TEST_SHARE_GATE");
    let read = fs::read(&taken);
    let request = read.map_err(Into::into).and_then(|read| {
        let request: Request =
            serde_json::from_slice(&read).context("a share request could not be read")?;
        ensure!(
            request.at <= now,
            "a share request from the future ({}) was dropped",
            request.at
        );
        ensure!(
            now.duration_since(request.at) <= STALE,
            "a share request from {} was too old to ask about",
            request.at
        );
        Ok(request)
    });
    // Why it was dropped is what the person is told, even when clearing it away fails too.
    if request.is_err() {
        let _ = remove(&taken);
    }
    request.map(Some)
}

/// What `RESULT` keeps of a window that came to `outcome` at `now`.
pub fn result(outcome: &str, now: Timestamp) -> String {
    format!("{outcome} ({now})")
}

/// What closing a window writes: its result, and that none waits for an answer any more.
pub fn closed(result: &str) -> [(&str, &str); 2] {
    [(RESULT, result), (OPEN, "")]
}

/// Whether a request is kept taken, which `take` says was lost if no window was put on record.
pub fn taken(dirs: &Dirs) -> bool {
    fs::symlink_metadata(dirs.data.join(REQUESTS).join(TAKING)).is_ok()
}

/// Lets go of the request `take` kept, once what came of it is on record.
pub fn done(dirs: &Dirs) -> anyhow::Result<()> {
    Ok(remove(&dirs.data.join(REQUESTS).join(TAKING))?)
}

/// The title, text and button of the window asking to share `count` notes in `folder`.
pub fn window(count: usize, folder: &str) -> (&'static str, String, &'static str) {
    let notes = match count {
        1 => "1 note".to_string(),
        n => format!("{n} notes"),
    };
    // Quoted and escaped: a folder's name is not the window's words.
    let place = match folder {
        "" => "your whole notes folder".to_string(),
        name => format!("{name:?}"),
    };
    let text = format!(
        "Share {notes} in {place}?\n\nYour AI's company search (search_company) will answer from \
         them, and from notes you add there later. Notes marked private, private folders and the \
         inbox stay private."
    );
    ("Share these notes?", text, "Share")
}

/// What `RESULT` keeps of a window that did not work.
pub fn failed(why: &anyhow::Error) -> String {
    format!("{FAILED}{why:#}")
}

/// What to say to `asker` of a last window that did not work. Why it did not may name a folder, so
/// only the person is told.
pub fn last_failure(dirs: &Dirs, asker: &Asker) -> anyhow::Result<Option<String>> {
    let held = Store::open(&dirs.data)?.meta(RESULT)?;
    Ok(held
        .as_deref()
        .and_then(|r| r.strip_prefix(FAILED))
        .map(|why| {
            if asker.meets_every_floor() {
                format!("the last window did not work: {why}")
            } else {
                "the last window did not work; `brain status` at your terminal says why".into()
            }
        }))
}

/// Stops sharing of every notes folder at once, with no window and no daemon, and drops a
/// request still waiting.
pub fn off(dirs: &Dirs) -> anyhow::Result<()> {
    Store::open(&dirs.data)?.clear_share()?;
    remove(&dirs.data.join(REQUESTS).join(REQUEST))?;
    Ok(())
}
