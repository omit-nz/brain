//! What a computer and the team sync relay both check, and neither of them decrypts: entries of a
//! signed log, signed requests, tickets and the bodies they exchange. It links no cipher, reads no
//! clock and makes no randomness: callers pass both.

#[macro_use]
mod codec;

mod body;
mod entry;
mod id;
mod refused;
mod request;
mod ticket;

pub use body::{
    AccessState, AccessWrite, Blobs, Commit, Conflicted, Cut, Got, JoinChallenge, JoinDone,
    JoinOpened, JoinRequest, JoinReveal, JoinState, JoinWelcome, Joins, Listed, Page, Prove,
    ReceiptBody, Receipts, Report, ServerMsg, Stored, Want,
};
pub use codec::{Reader, Wire};
pub use entry::{Entry, Head, SUITE};
pub use id::Id;
pub use refused::{Code, Refused};
pub use request::{
    FRESH_MS, Method, Request, Response, SIGNATURE_HEADER, sign_request, verify_request,
};
pub use ticket::Ticket;

tagged! {
    /// What an access list lets a key do in a log.
    pub enum Right {
        Read = 0,
        Write = 1,
        Admin = 2,
        Recover = 3,
        Removed { until_seq: u64 } = 4,
    }
}
