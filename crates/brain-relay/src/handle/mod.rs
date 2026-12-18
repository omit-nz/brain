//! A request, checked and answered, against the storage of one log.

pub mod access;
pub mod cut;
pub mod entries;
pub mod removed;

use brain_wire::{Id, Request, Response};

use crate::route::Route;
use crate::sql::{Result, Sql};

/// A blob to put in R2 under `key()`, which must hold exactly the bytes whose SHA-256 is `sha256`.
/// The hash is spelled once: the key is made from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blob {
    pub org: Id,
    pub sha256: [u8; 32],
    pub bytes: Vec<u8>,
}

impl Blob {
    /// `o/{org}/b/{sha256}`, both in lowercase hex, so one organisation's blobs can be counted and
    /// deleted by their prefix.
    pub fn key(&self) -> String {
        let hash: String = self.sha256.iter().map(|b| format!("{b:02x}")).collect();
        format!("o/{}/b/{hash}", self.org.hex())
    }
}

/// What the shell does next with a request the library has judged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Then {
    Reply(Response),
    /// Put these in R2, then `record_blobs` and reply.
    PutBlobs(Vec<Blob>),
    /// Read these R2 keys and reply with what is there.
    GetBlobs(Vec<String>),
    /// Accept the WebSocket.
    Socket,
}

/// `creator_is_team_admin` is what the shell asked the team object (through `is_admin`) before a
/// log's first commit. For the team log itself it is true, and only "the signer is Admin in the
/// commit's own list" applies.
pub fn handle(
    db: &dyn Sql,
    now_ms: u64,
    route: &Route,
    req: &Request,
    creator_is_team_admin: bool,
) -> Result<Then> {
    let _ = (db, now_ms, route, req, creator_is_team_admin);
    todo!("Task 5")
}

/// Records that the log holds these blobs, once R2 has them.
pub fn record_blobs(db: &dyn Sql, hashes: &[[u8; 32]]) -> Result<()> {
    let _ = (db, hashes);
    todo!("Task 5")
}
