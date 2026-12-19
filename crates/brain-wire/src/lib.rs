//! What a computer and the team sync relay both check without opening anything sealed: entries of a
//! signed log, signed requests, tickets and the bodies they exchange. It links no cipher, reads no
//! clock and makes no randomness: callers pass both.

#[macro_use]
mod codec;

mod body;
mod entry;
mod id;
mod owners;
mod refused;
mod request;
mod ticket;

use ed25519_dalek::{Signature, VerifyingKey};

pub use body::{
    AccessState, AccessWrite, Blobs, Challenged, Commit, Conflicted, Cut, Got, JoinChallenge,
    JoinDone, JoinHold, JoinOpened, JoinRefuse, JoinRequest, JoinReveal, JoinState, JoinWelcome,
    Joins, KeyAt, Listed, Page, Prove, ReceiptBody, Receipts, RecoveryAct, RecoveryState, Report,
    ServerMsg, Stored, Want,
};
pub use codec::{Reader, Wire};
pub use entry::{Entry, Head, SUITE};
pub use id::Id;
pub use owners::{Endorsed, Endorsement, OWNERS, OwnerSet, Sets, WantSets};
pub use refused::{Code, Refused};
pub use request::{
    FRESH_MS, MOST_BLOB_BYTES, MOST_BLOBS, MOST_ENTRY_BYTES, MOST_RECEIPT_BYTES, Method, Request,
    Response, SIGNATURE_HEADER, sign_request, verify_request,
};
pub use ticket::{TICKET_HEADER, Ticket};

/// How a raw key and signature are checked, everywhere: strictly, so a signature holds for one
/// message and no small order key holds for any.
pub(crate) fn verify_raw(
    key: &[u8; 32],
    message: &[u8],
    signature: &[u8; 64],
) -> Result<(), Refused> {
    VerifyingKey::from_bytes(key)
        .and_then(|key| key.verify_strict(message, &Signature::from_bytes(signature)))
        .map_err(|_| Refused::BadSignature)
}

tagged! {
    /// What an access list lets a key do in a log. A removed key reads up to `until_seq`; `hash`
    /// is that entry's, so it can be told a head that ends there. `Dropped` is a key an owner set
    /// removed, with no end yet: it writes nothing and reads nothing until an Admin's access write
    /// makes it `Removed` at or after the head where the set landed.
    pub enum Right {
        Read = 0,
        Write = 1,
        Admin = 2,
        Recover = 3,
        Removed { until_seq: u64, hash: [u8; 32] } = 4,
        Dropped = 5,
    }
}
