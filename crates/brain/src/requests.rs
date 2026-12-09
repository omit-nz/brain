//! What a person, or their AI tool, asks the daemon to ask them about in a window: one file of each
//! kind under `<data>/requests/`, named for its kind, which the daemon takes and asks about.

use std::path::Path;
use std::{fs, io};

use anyhow::{Context, bail, ensure};
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Privacy, remove, remove_any, rename_within, write_atomic};
use jiff::{SignedDuration, Timestamp};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::import::wait_at_gate;

pub const FOLDER: &str = "requests";
/// How old a request can be and still open a window.
const STALE: SignedDuration = SignedDuration::from_mins(10);

/// What whoever asked is told once a request waits for its window: nothing is `done` until the
/// person says yes.
pub fn asked(done: &str) -> String {
    format!("brain is asking you in a window on your screen; nothing is {done} until you say yes")
}

/// When a request was asked, which every kind says.
#[derive(serde::Deserialize)]
struct Asked {
    at: Timestamp,
}

/// The kind of request `file` holds, as the person is told of it: `share` for `share.json`.
fn kind(file: &str) -> &str {
    file.strip_suffix(".json").unwrap_or(file)
}

/// Where a request is kept while the daemon reads it.
fn taking(file: &str) -> String {
    format!("{}.taking", kind(file))
}

/// Leaves `request` in `file` for the daemon, replacing any older one.
pub fn write(dirs: &Dirs, file: &str, request: &impl Serialize) -> anyhow::Result<()> {
    let rel = Path::new(FOLDER).join(file);
    write_atomic(
        &dirs.data,
        &rel,
        &serde_json::to_vec(request)?,
        Privacy::Private,
    )?;
    Ok(())
}

/// Whether there is anything in `file` for `take` to read or clear away.
pub fn waiting(dirs: &Dirs, file: &str) -> bool {
    let folder = dirs.data.join(FOLDER);
    [file, &taking(file)]
        .iter()
        .any(|name| fs::symlink_metadata(folder.join(name)).is_ok())
}

/// The request waiting in `file`, moved aside before it is read, so one left meanwhile is a new
/// file. It stays moved aside until `done`, so a stop before what came of it is on record is said
/// next serve as a request lost. An error is a request that opens no window, and is gone.
pub fn take<T: DeserializeOwned>(
    dirs: &Dirs,
    file: &str,
    now: Timestamp,
) -> anyhow::Result<Option<T>> {
    let kind = kind(file);
    let folder = dirs.data.join(FOLDER);
    let taken = folder.join(taking(file));
    // Only the daemon takes, one at a time, so one found here is from a daemon that stopped.
    if fs::symlink_metadata(&taken).is_ok() {
        remove_any(&taken)?;
        bail!("a {kind} request was lost when brain stopped; ask again");
    }
    match rename_within(&folder, Path::new(file), Path::new(&taking(file))) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        moved => moved?,
    }
    wait_at_gate(&format!("BRAIN_TEST_{}_GATE", kind.to_uppercase()));
    let read = fs::read(&taken);
    let request = read.map_err(Into::into).and_then(|read| {
        let unreadable = || format!("a {kind} request could not be read");
        let Asked { at } = serde_json::from_slice(&read).with_context(unreadable)?;
        ensure!(
            at <= now,
            "a {kind} request from the future ({at}) was dropped"
        );
        ensure!(
            now.duration_since(at) <= STALE,
            "a {kind} request from {at} was too old to ask about"
        );
        serde_json::from_slice(&read).with_context(unreadable)
    });
    // Why it was dropped is what the person is told, even when clearing it away fails too.
    if request.is_err() {
        let _ = remove(&taken);
    }
    request.map(Some)
}

/// Whether a request is kept taken, which `take` says was lost if nothing came of it on record.
pub fn taken(dirs: &Dirs, file: &str) -> bool {
    fs::symlink_metadata(dirs.data.join(FOLDER).join(taking(file))).is_ok()
}

/// Lets go of the request `take` kept, once what came of it is on record.
pub fn done(dirs: &Dirs, file: &str) -> anyhow::Result<()> {
    Ok(remove(&dirs.data.join(FOLDER).join(taking(file)))?)
}
