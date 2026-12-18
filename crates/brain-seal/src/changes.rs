//! A batch of file changes, the signed body of a file entry.

use crate::codec::{Canonical, Reader, Writer};
use crate::payload::{Clear, Position, message};
use crate::roster::ActorKind;
use crate::{Error, Id, IdentityKey, IdentityPublic, IdentitySignature, Result, verify_identity};

/// The domain of a signed batch of changes.
pub const CHANGES: &[u8] = b"brain changes v1";

/// The most changes one entry carries under one signature.
pub const MOST_CHANGES: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    Put {
        file: Id,
        base: Option<u64>,
        blob: [u8; 32],
        path: String,
    },
    Move {
        file: Id,
        base: u64,
        path: String,
    },
    Delete {
        file: Id,
        base: u64,
    },
    /// Sealed and synced by `brain sync verify`, written to no disk.
    Canary {
        file: Id,
        blob: [u8; 32],
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub actor: ActorKind,
    pub act: Act,
}

/// One to `MOST_CHANGES` changes by one computer. `at_ms` is its own clock and orders nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changes {
    pub device: Id,
    pub at_ms: u64,
    pub changes: Vec<Change>,
}

impl Changes {
    /// Whether the batch holds one to `MOST_CHANGES` changes, which a reader and a roster both
    /// refuse to go outside.
    pub(crate) fn is_sized(&self) -> bool {
        (1..=MOST_CHANGES).contains(&self.changes.len())
    }
}

/// Changes signed by the computer's identity in the place of their entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedChanges {
    pub changes: Changes,
    pub signature: IdentitySignature,
}

impl SignedChanges {
    pub fn new(
        changes: Changes,
        key: &IdentityKey,
        position: &Position,
        clear: &Clear,
    ) -> SignedChanges {
        let signature = key.sign(CHANGES, &message(position, clear, &changes.to_bytes()));
        SignedChanges { changes, signature }
    }

    /// Holds only if `signer`'s two halves both signed these changes in this place.
    pub fn verify(
        &self,
        signer: &IdentityPublic,
        position: &Position,
        clear: &Clear,
    ) -> Result<()> {
        let body = message(position, clear, &self.changes.to_bytes());
        verify_identity(signer, CHANGES, &body, &self.signature)
    }
}

impl Canonical for Act {
    fn write(&self, w: &mut Writer) {
        match self {
            Act::Put {
                file,
                base,
                blob,
                path,
            } => {
                w.u8(0).raw(file).option(base.as_ref(), |w, base| {
                    w.u64(*base);
                });
                w.raw(blob).bytes(path.as_bytes());
            }
            Act::Move { file, base, path } => {
                w.u8(1).raw(file).u64(*base).bytes(path.as_bytes());
            }
            Act::Delete { file, base } => {
                w.u8(2).raw(file).u64(*base);
            }
            Act::Canary { file, blob } => {
                w.u8(3).raw(file).raw(blob);
            }
        }
    }

    fn read(r: &mut Reader) -> Result<Self> {
        Ok(match r.u8()? {
            0 => Act::Put {
                file: r.array()?,
                base: r.option(Reader::u64)?,
                blob: r.array()?,
                path: r.string()?,
            },
            1 => Act::Move {
                file: r.array()?,
                base: r.u64()?,
                path: r.string()?,
            },
            2 => Act::Delete {
                file: r.array()?,
                base: r.u64()?,
            },
            3 => Act::Canary {
                file: r.array()?,
                blob: r.array()?,
            },
            _ => return Err(Error::Malformed),
        })
    }
}

impl Canonical for Change {
    fn write(&self, w: &mut Writer) {
        self.actor.write(w);
        self.act.write(w);
    }

    fn read(r: &mut Reader) -> Result<Self> {
        Ok(Change {
            actor: Canonical::read(r)?,
            act: Canonical::read(r)?,
        })
    }
}

impl Canonical for Changes {
    fn write(&self, w: &mut Writer) {
        w.raw(&self.device).u64(self.at_ms).list(&self.changes);
    }

    fn read(r: &mut Reader) -> Result<Self> {
        let changes = Changes {
            device: r.array()?,
            at_ms: r.u64()?,
            changes: r.list()?,
        };
        if !changes.is_sized() {
            return Err(Error::Malformed);
        }
        Ok(changes)
    }
}

impl Canonical for SignedChanges {
    fn write(&self, w: &mut Writer) {
        self.changes.write(w);
        self.signature.write(w);
    }

    fn read(r: &mut Reader) -> Result<Self> {
        Ok(SignedChanges {
            changes: Canonical::read(r)?,
            signature: Canonical::read(r)?,
        })
    }
}
