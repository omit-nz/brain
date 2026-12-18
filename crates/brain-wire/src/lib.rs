//! What a computer and the team sync relay both check, and neither of them decrypts: entries of a
//! signed log and why one was not taken. It links no cipher, reads no
//! clock and makes no randomness: callers pass both.

#[macro_use]
mod codec;
mod entry;
mod id;
mod refused;

pub use codec::{Reader, Wire};
pub use entry::{Entry, Head, SUITE};
pub use id::Id;
pub use refused::{Code, Refused};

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
