//! `brain share`: the folder a person asks to share. A request grants nothing: the daemon asks
//! them in a window, and only their yes does.

use brain_platform::fs::is_folder;
use std::path::{Component, Path, PathBuf};
use std::{fs, io};

use anyhow::{Context, anyhow, bail, ensure};
use brain_index::store::Store;
use brain_note::sharing::named_private;
use brain_note::{Vault, under};
use brain_platform::dialog;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{
    Privacy, file_id, is_link, remove, remove_any, rename_within, write_atomic,
};
use jiff::{SignedDuration, Timestamp};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::daemon;
use crate::import::wait_at_gate;

pub const REQUESTS: &str = "requests";
/// How old a request can be and still open a window.
const STALE: SignedDuration = SignedDuration::from_mins(10);
/// One kind of request a window is asked about: its files in `REQUESTS`, and the store's keys for
/// what the last window did and for one still waiting for its answer.
pub struct Queue {
    /// What it is called where it is said.
    pub label: &'static str,
    pub request: &'static str,
    /// A request the daemon is reading.
    taking: &'static str,
    pub result: &'static str,
    /// Not empty while a window waits for its answer.
    pub open: &'static str,
}

pub const SHARE: Queue = Queue {
    label: "share",
    request: "share.json",
    taking: "share.taking",
    result: "share.result",
    open: "share.open",
};

pub const PLUGIN: Queue = Queue {
    label: "plugin",
    request: "plugin.json",
    taking: "plugin.taking",
    result: "plugin.result",
    open: "plugin.open",
};

impl Queue {
    /// What closing a window writes: its result, and that none waits for an answer any more.
    pub fn closed<'a>(&self, result: &'a str) -> [(&'static str, &'a str); 2] {
        [(self.result, result), (self.open, "")]
    }
}

/// A request says when it was asked.
pub trait Dated {
    fn at(&self) -> Timestamp;
    /// What it asks about, said ahead of why it was dropped.
    fn subject(&self) -> Option<String> {
        None
    }
}

impl Dated for Request {
    fn at(&self) -> Timestamp {
        self.at
    }
}

/// What a queue's `result` starts with when the last window did not work.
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

/// Where brain saves what an AI writes in this vault: the inbox before brain has a record of it.
pub fn save_folder(store: &Store, vault: &Vault) -> anyhow::Result<PathBuf> {
    Ok(match store.vault_id(&vault.root)? {
        Some(id) => store.save_folder(&id)?,
        None => vault.layout.inbox.clone(),
    })
}

/// Leaves a request for the daemon to ask the person about, replacing any older one. With no
/// daemon to show the window it fails with `no_daemon`, which is worded for whoever asked.
pub fn ask(
    dirs: &Dirs,
    vault: &Vault,
    typed: &str,
    now: Timestamp,
    no_daemon: impl FnOnce() -> String,
) -> anyhow::Result<()> {
    let store = Store::open(&dirs.data)?;
    let save = save_folder(&store, vault)?;
    let folder = resolve(vault, &save, typed)?;
    ensure!(
        dialog::supported(),
        "windows are macOS only at first, so nothing can be shared here yet"
    );
    if !daemon::running(dirs) {
        bail!(no_daemon());
    }
    let request = Request {
        vault: vault.root.clone(),
        folder,
        at: now,
        offs: store.share_offs()?,
    };
    leave(dirs, &SHARE, &request)
}

/// Writes `request` where the daemon looks, replacing any older one of its queue.
pub fn leave(dirs: &Dirs, queue: &Queue, request: &impl Serialize) -> anyhow::Result<()> {
    let rel = Path::new(REQUESTS).join(queue.request);
    let raw = serde_json::to_vec(request)?;
    write_atomic(&dirs.data, &rel, &raw, Privacy::Private)?;
    Ok(())
}

/// Whether there is anything for `take` to read or clear away.
pub fn waiting(dirs: &Dirs, queue: &Queue) -> bool {
    let folder = dirs.data.join(REQUESTS);
    [queue.request, queue.taking]
        .iter()
        .any(|name| fs::symlink_metadata(folder.join(name)).is_ok())
}

/// The waiting request, moved aside before it is read, so one left meanwhile is a new file. It
/// stays moved aside until `done`, so a stop before the window is on record is said next serve as a
/// request lost. An error is a request that opens no window, and is gone.
pub fn take<T: Dated + DeserializeOwned>(
    dirs: &Dirs,
    queue: &Queue,
    now: Timestamp,
) -> anyhow::Result<Option<T>> {
    let folder = dirs.data.join(REQUESTS);
    let taking = folder.join(queue.taking);
    let label = queue.label;
    // Only the daemon takes, one at a time, so one found here is from a daemon that stopped.
    if let Ok(held) = fs::symlink_metadata(&taking) {
        // Only a file is read: anything else could hold the daemon.
        let subject = held
            .is_file()
            .then(|| fs::read(&taking).ok())
            .flatten()
            .and_then(|read| serde_json::from_slice::<T>(&read).ok())
            .and_then(|request| request.subject());
        remove_any(&taking)?;
        let lost = anyhow!("a {label} request was lost when brain stopped; ask again");
        return Err(of_subject(subject, lost));
    }
    match rename_within(&folder, Path::new(queue.request), Path::new(queue.taking)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        moved => moved?,
    }
    wait_at_gate("BRAIN_TEST_SHARE_GATE");
    let read = fs::read(&taking);
    let request = read.map_err(Into::into).and_then(|read| {
        let request: T = serde_json::from_slice(&read)
            .with_context(|| format!("a {label} request could not be read"))?;
        let at = request.at();
        let dated = || {
            ensure!(
                at <= now,
                "a {label} request from the future ({at}) was dropped"
            );
            ensure!(
                now.duration_since(at) <= STALE,
                "a {label} request from {at} was too old to ask about"
            );
            Ok(())
        };
        dated().map_err(|e| of_subject(request.subject(), e))?;
        Ok(request)
    });
    // Why it was dropped is what the person is told, even when clearing it away fails too.
    if request.is_err() {
        let _ = remove(&taking);
    }
    request.map(Some)
}

fn of_subject(subject: Option<String>, e: anyhow::Error) -> anyhow::Error {
    match subject {
        Some(subject) => e.context(subject),
        None => e,
    }
}

/// What a queue's `result` keeps of a window that came to `outcome` at `now`.
pub fn result(outcome: &str, now: Timestamp) -> String {
    format!("{outcome} ({now})")
}

/// Whether a request is kept taken, which `take` says was lost if no window was put on record.
pub fn taken(dirs: &Dirs, queue: &Queue) -> bool {
    fs::symlink_metadata(dirs.data.join(REQUESTS).join(queue.taking)).is_ok()
}

/// Lets go of the request `take` kept, once what came of it is on record.
pub fn done(dirs: &Dirs, queue: &Queue) -> anyhow::Result<()> {
    Ok(remove(&dirs.data.join(REQUESTS).join(queue.taking))?)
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

/// What a queue's `result` keeps of a window that did not work.
pub fn failed(why: &anyhow::Error) -> String {
    format!("{FAILED}{why:#}")
}

/// What to say of a last window that did not work.
pub fn last_failure(dirs: &Dirs) -> anyhow::Result<Option<String>> {
    let held = Store::open(&dirs.data)?.meta(SHARE.result)?;
    Ok(held
        .as_deref()
        .and_then(|r| r.strip_prefix(FAILED))
        .map(|why| format!("the last window did not work: {why}")))
}

/// Stops sharing of every notes folder at once, with no window and no daemon, and drops a
/// request still waiting.
pub fn off(dirs: &Dirs) -> anyhow::Result<()> {
    Store::open(&dirs.data)?.clear_share()?;
    remove(&dirs.data.join(REQUESTS).join(SHARE.request))?;
    Ok(())
}
