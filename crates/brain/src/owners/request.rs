//! Owner requests: a declaration or a removal left for the daemon, one file per room, so a newer
//! request for a room replaces the older and a request for another room waits beside it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use brain_platform::dirs::Dirs;
use brain_platform::fs::{Privacy, write_atomic};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::share::REQUESTS;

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
