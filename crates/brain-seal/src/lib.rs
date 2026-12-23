//! All the cryptography of team sync, and nothing else: sealing, padding, keys and signatures. It
//! does no input or output, opens no database and depends on no other part of brain. It has not
//! been independently audited. `DESIGN.md` writes down every byte.

mod changes;
mod codec;
pub mod codes;
pub mod join;
mod keys;
mod pad;
mod payload;
mod receipt;
mod roster;
mod seal;

pub use changes::{Act, CHANGES, Change, Changes, MOST_CHANGES, SignedChanges};
pub use codec::{Canonical, Reader, Writer};
pub use keys::{
    DeviceSeed, EpochKey, IdentityKey, IdentityPublic, IdentitySignature, JoinSeed, WrapPublic,
    WrapSecret, verify_identity,
};
pub use pad::{pad, padded_len, unpad};
pub use payload::{APPROVE, Approval, Clear, OP, Payload, Position, Sealed, SignedOp};
pub use receipt::{RECEIPT, Receipt};
pub use roster::{
    ActorKind, Added, Anchor, Computer, Device, Folder, FolderOp, Held, Listing, LogKeys, Logged,
    MOST_DEVICES, MOST_LISTED, Member, Op, Opened, Person, Proposable, Removed, Role, Team, TeamOp,
    log_keys,
};
pub use seal::{
    BackCtx, FileCtx, WrapCtx, WrapKind, open_back_link, open_file, open_payload, seal_back_link,
    seal_file, seal_payload, unwrap, wrap,
};

/// An organisation, a log or a file: 16 random bytes.
pub type Id = [u8; 16];

/// Why bytes were not opened. Nothing of what was in them comes with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("an unknown suite byte")]
    Suite,
    #[error("bytes of the wrong shape")]
    Malformed,
    #[error("not the blob the entry names")]
    Hash,
    #[error("sealed under another key or for another place")]
    Commitment,
    #[error("does not open")]
    Open,
    #[error("not signed by this key")]
    Signature,
    #[error("the key encapsulation was refused")]
    Decapsulation,
}

pub type Result<T> = std::result::Result<T, Error>;

/// Why the roster did not take an entry. A caller tells only a held entry from a skipped one: a
/// `NotYet` waits for what it needs (a team log not read yet), and a `Rule` is refused for good,
/// naming the rule so a test can say which one refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refused {
    #[error("held until the log it depends on is read")]
    NotYet,
    /// The team has moved to rules this version does not know: nothing after them can be judged.
    #[error("the team follows rules this version does not know")]
    Newer,
    #[error("refused by the rule: {0}")]
    Rule(&'static str),
}

impl From<Error> for Refused {
    fn from(error: Error) -> Refused {
        Refused::Rule(match error {
            Error::Suite => "suite",
            Error::Malformed => "malformed",
            Error::Hash => "hash",
            Error::Commitment => "commitment",
            Error::Open => "open",
            Error::Signature => "signature",
            Error::Decapsulation => "decapsulation",
        })
    }
}

/// Seals with the random bytes chosen by the caller, so a vector can be driven.
#[cfg(feature = "testing")]
pub mod testing {
    pub use crate::keys::{verify_ml_dsa, wrap_pair};
    pub use crate::seal::open_hpke;
    pub use crate::seal::{
        aead_seal, seal_back_link_with as seal_back_link, seal_file_raw,
        seal_file_with as seal_file, seal_payload_raw, seal_payload_with as seal_payload,
    };
}
