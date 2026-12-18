//! All the cryptography of team sync, and nothing else: sealing, padding, keys and signatures. It
//! does no input or output, opens no database and depends on no other part of brain. It has not
//! been independently audited. `DESIGN.md` writes down every byte.

mod changes;
mod codec;
mod keys;
mod pad;
mod payload;
mod roster;
mod seal;

pub use changes::{Act, CHANGES, Change, Changes, MOST_CHANGES, SignedChanges};
pub use codec::{Canonical, Reader, Writer};
pub use keys::{
    DeviceSeed, EpochKey, IdentityKey, IdentityPublic, IdentitySignature, WrapPublic, WrapSecret,
    verify_identity,
};
pub use pad::{pad, padded_len, unpad};
pub use payload::{Clear, OP, Payload, Position, Sealed, SignedOp};
pub use roster::{ActorKind, Device, FolderOp, Held, Member, Op, Proposable, Role, TeamOp};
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
