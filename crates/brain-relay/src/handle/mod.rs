//! A request, checked and answered, against the storage of one log.

pub mod access;
mod commit;
pub mod cut;
pub mod entries;
pub mod removed;
pub(crate) mod store;

use brain_wire::{Id, Refused, Request, Response, verify_request};
use sha2::{Digest, Sha256};

use crate::route::{Route, What};
use crate::sql::{Result, Sql};

/// A blob to put in R2 under `key()`. The hash is made from the bytes when the blob is built, so
/// the key and the bytes cannot disagree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blob {
    org: Id,
    sha256: [u8; 32],
    bytes: Vec<u8>,
}

impl Blob {
    pub fn new(org: Id, bytes: Vec<u8>) -> Self {
        Blob {
            org,
            sha256: Sha256::digest(&bytes).into(),
            bytes,
        }
    }

    pub fn org(&self) -> Id {
        self.org
    }

    pub fn sha256(&self) -> [u8; 32] {
        self.sha256
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// `o/{org}/b/{sha256}`, both in lowercase hex, so one organisation's blobs can be counted and
    /// deleted by their prefix.
    pub fn key(&self) -> String {
        blob_key(self.org, &self.sha256)
    }
}

fn blob_key(org: Id, sha256: &[u8; 32]) -> String {
    let hash: String = sha256.iter().map(|b| format!("{b:02x}")).collect();
    format!("o/{}/b/{hash}", org.hex())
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
/// commit's own list" applies. The caller runs each call in one transaction and rolls that back on
/// an error: a commit is several writes.
pub fn handle(
    db: &dyn Sql,
    now_ms: u64,
    route: &Route,
    req: &Request,
    creator_is_team_admin: bool,
) -> Result<Then> {
    // A request is judged only as the operation its own signed path names.
    if crate::route::route(req) != Ok(*route) {
        return Ok(access::refuse(Refused::NotFound));
    }
    let then = match route.what {
        What::PostEntries => entries::post_entries(db, now_ms, route, req, creator_is_team_admin),
        What::GetEntries => entries::get_entries(db, now_ms, route, req),
        What::GetAccess => access::get_access(db, now_ms, route, req),
        What::PostBlobs => entries::post_blobs(db, now_ms, route, req),
        What::GetBlobs => entries::get_blobs(db, now_ms, route, req),
        What::PostRemoved => removed::post_receipt(db, now_ms, route, req),
        What::GetRemoved => removed::get_receipts(db, now_ms, route, req),
        What::Socket => access::open_socket(db, now_ms, req),
        What::PostJoin
        | What::GetJoinList
        | What::GetJoin(_)
        | What::PostChallenge(_)
        | What::PostReveal(_)
        | What::PostWelcome(_)
        | What::PostDone(_)
        | What::PostRefuse(_)
        | What::HoldJoin(_) => crate::join::serve(db, now_ms, route.what, req),
        // Nothing is taken on these yet.
        _ => Ok(match access::signed(db, now_ms, req)? {
            Ok(_) => access::refuse(Refused::Unlisted),
            Err(refused) => access::refuse(refused),
        }),
    }?;
    // The relay's own record that a removed computer was turned away, whatever its software says.
    if let Then::Reply(Response { status: 403, .. }) = &then
        && let Ok((key, _)) = verify_request(req, now_ms)
    {
        removed::note_refused(db, now_ms, &key)?;
    }
    Ok(then)
}

/// Records that the log holds these blobs, once R2 has them.
pub fn record_blobs(db: &dyn Sql, hashes: &[[u8; 32]]) -> Result<()> {
    store::ensure(db)?;
    for hash in hashes {
        let args = [store::blob(hash)];
        db.exec("INSERT OR IGNORE INTO blobs(id) VALUES(?)", &args)?;
    }
    Ok(())
}
