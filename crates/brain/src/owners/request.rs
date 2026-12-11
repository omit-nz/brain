//! Owner requests: a declaration or a removal left for the daemon, one file per room, so a newer
//! request for a room replaces the older and a request for another room waits beside it.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Context;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Privacy, write_atomic};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::share::{REQUESTS, fresh, let_go, set_aside};

/// The request the daemon has taken, kept until what its window answered is acted on.
const TAKING: &str = "owner.taking";

/// An owner as declared, waiting for the person's yes.
#[derive(Debug, Serialize, Deserialize)]
pub struct Declaration {
    pub room: String,
    #[serde(rename = "as")]
    pub reader: String,
    /// Canonical.
    pub folder: PathBuf,
    /// The folder's repository: its canonical common git folder.
    pub repo: PathBuf,
    /// The program resolved to its canonical path, then its arguments as given.
    pub start: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub at: Timestamp,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "request", rename_all = "lowercase")]
pub enum Request {
    Declare(Declaration),
    Remove { room: String, at: Timestamp },
}

impl Request {
    pub fn room(&self) -> &str {
        match self {
            Request::Declare(d) => &d.room,
            Request::Remove { room, .. } => room,
        }
    }

    fn at(&self) -> Timestamp {
        match self {
            Request::Declare(d) => d.at,
            Request::Remove { at, .. } => *at,
        }
    }
}

/// The file a request for `room` waits in: named by a hash, so no room name reaches a path.
fn file(room: &str) -> String {
    let hash = Sha256::digest(room.as_bytes());
    let hex: String = hash[..8].iter().map(|b| format!("{b:02x}")).collect();
    format!("owner-{hex}.json")
}

/// Leaves `request` for the daemon, in place of any older one for its room.
pub fn ask(dirs: &Dirs, request: &Request) -> anyhow::Result<()> {
    let rel = Path::new(REQUESTS).join(file(request.room()));
    write_atomic(
        &dirs.data,
        &rel,
        &serde_json::to_vec(request)?,
        Privacy::Private,
    )?;
    Ok(())
}

/// The request to ask about next: one a daemon took and never saw answered, or else the oldest
/// waiting, moved aside before it is read. It stays taken until `done`, so a daemon stopped while
/// its window was open asks again on start, and a request for another room waits behind it. An
/// error is a request that opens no window, and is gone.
pub fn take(dirs: &Dirs, now: Timestamp) -> anyhow::Result<Option<Request>> {
    let taken = dirs.data.join(REQUESTS).join(TAKING);
    if fs::symlink_metadata(&taken).is_err() {
        let Some(name) = oldest(dirs)? else {
            return Ok(None);
        };
        if !set_aside(dirs, &name, TAKING)? {
            return Ok(None);
        }
    }
    let request = fs::read(&taken).map_err(Into::into).and_then(|read| {
        let request: Request =
            serde_json::from_slice(&read).context("an owner request could not be read")?;
        let what = format!("an owner request for room {:?}", request.room());
        fresh(request.at(), now, &what)?;
        Ok(request)
    });
    if request.is_err() {
        let _ = let_go(dirs, TAKING);
    }
    request.map(Some)
}

/// Lets go of the request `take` kept, once what came of it is acted on.
pub fn done(dirs: &Dirs) -> anyhow::Result<()> {
    let_go(dirs, TAKING)
}

/// The file name of the request left first.
fn oldest(dirs: &Dirs) -> anyhow::Result<Option<String>> {
    let entries = match fs::read_dir(dirs.data.join(REQUESTS)) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).context("reading the owner requests"),
    };
    let mut waiting = Vec::new();
    for e in entries {
        let e = e?;
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with("owner-") && name.ends_with(".json") {
            waiting.push((e.metadata()?.modified()?, name));
        }
    }
    Ok(waiting.into_iter().min().map(|(_, name)| name))
}

/// The title, text and button of the window asking for a yes to `d`. Every argument and env
/// value is quoted and escaped, so none can pass for the window's own words.
pub fn window(d: &Declaration) -> (&'static str, String, &'static str) {
    let start: Vec<String> = d.start.iter().map(|a| format!("{a:?}")).collect();
    let env: Vec<String> = d
        .env
        .iter()
        .map(|(k, v)| format!("{}={v:?}", k.escape_debug()))
        .collect();
    let room = &d.room;
    let text = format!(
        "Let brain start this when a post lands in {room}? {} in {}, with {}. It reads the \
         room's posts and sends them to the model it runs, and it loads that folder's own agent \
         settings. It edits and commits only on branch owner/{room} in its own copy, never pushes \
         or merges, and its changes to protected files are undone.",
        start.join(" "),
        d.folder.to_string_lossy().escape_debug(),
        env.join(", "),
    );
    ("Start an owner?", text, "Start")
}
