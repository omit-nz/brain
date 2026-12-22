//! An entry's payload: a clear part and a sealed part, and what the sealed part opens to. The
//! signature of an operation or of a batch of changes covers the place of its entry, the clear part
//! and the signed body, so none of the three can be moved.

use crate::changes::SignedChanges;
use crate::codec::{Canonical, Reader, Writer};
use crate::roster::Op;
use crate::{BackCtx, WrapCtx, WrapKind, WrapPublic, seal_back_link, verify_identity, wrap};
use crate::{EpochKey, Error, Id, IdentityKey, IdentityPublic, IdentitySignature, Result};

/// The domain of a signed control operation.
pub const OP: &[u8] = b"brain op v1";

/// The domain of an approval of one.
pub const APPROVE: &[u8] = b"brain approve v1";

/// Where an entry sits. `epoch` is the entry header's, which wraps and back links are bound to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    pub org: Id,
    pub log: Id,
    pub seq: u64,
    pub prev: [u8; 32],
    pub epoch: u32,
}

impl Canonical for Position {
    fn write(&self, w: &mut Writer) {
        w.raw(&self.org)
            .raw(&self.log)
            .u64(self.seq)
            .raw(&self.prev)
            .u32(self.epoch);
    }

    fn read(r: &mut Reader) -> Result<Self> {
        Ok(Position {
            org: r.array()?,
            log: r.array()?,
            seq: r.u64()?,
            prev: r.array()?,
            epoch: r.u32()?,
        })
    }
}

/// The part of a payload anyone may read: anonymous wraps of the log's key, one for each new
/// recipient, and on a `NewEpoch` the previous key sealed under the new one. It names no one.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Clear {
    pub wraps: Vec<Vec<u8>>,
    pub back: Option<Vec<u8>>,
}

impl Clear {
    /// The epoch whose key the back link says it holds, read from its layout: suite byte 1, then
    /// the epoch.
    pub fn links(&self) -> Option<u32> {
        let (&suite, rest) = self.back.as_ref()?.split_first()?;
        let epoch = rest.first_chunk().filter(|_| suite == 1)?;
        Some(u32::from_be_bytes(*epoch))
    }

    /// Wraps `key` to each of `to`, and, given the previous epoch and its key, seals that under
    /// `key`. No key's bytes leave this crate.
    pub fn new(
        org: Id,
        log: Id,
        epoch: u32,
        key: &EpochKey,
        previous: Option<(u32, &EpochKey)>,
        to: &[WrapPublic],
    ) -> Result<Clear> {
        let ctx = WrapCtx {
            kind: WrapKind::LogKey,
            org,
            log,
            epoch,
        };
        let wraps = to
            .iter()
            .map(|to| wrap(to, &ctx, &key.to_bytes()[..]))
            .collect::<Result<_>>()?;
        let ctx = BackCtx { org, log, epoch };
        let back = previous.map(|(from, old)| seal_back_link(key, &ctx, from, old));
        Ok(Clear { wraps, back })
    }
}

impl Canonical for Clear {
    fn write(&self, w: &mut Writer) {
        w.u32(u32::try_from(self.wraps.len()).expect("under 4 GiB"));
        self.wraps.iter().for_each(|wrap| {
            w.bytes(wrap);
        });
        w.option(self.back.as_ref(), |w, back| {
            w.bytes(back);
        });
    }

    fn read(r: &mut Reader) -> Result<Self> {
        Ok(Clear {
            wraps: (0..r.count()?).map(|_| r.bytes()).collect::<Result<_>>()?,
            back: r.option(Reader::bytes)?,
        })
    }
}

/// An entry's payload as the relay stores it: the clear part and the sealed part, which opens
/// to a `Sealed`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Payload {
    pub clear: Clear,
    pub sealed: Vec<u8>,
}

impl Canonical for Payload {
    fn write(&self, w: &mut Writer) {
        self.clear.write(w);
        w.bytes(&self.sealed);
    }

    fn read(r: &mut Reader) -> Result<Self> {
        Ok(Payload {
            clear: Canonical::read(r)?,
            sealed: r.bytes()?,
        })
    }
}

/// One operation, signed by the computer that acts, `by`, in the place of its entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedOp {
    pub op: Op,
    pub by: Id,
    pub signature: IdentitySignature,
    /// At most `MOST_APPROVALS`.
    pub approvals: Vec<Approval>,
}

/// The most approvals of one operation. One is in use, the recovery kit's; the second is room.
const MOST_APPROVALS: usize = 2;

/// A yes to a `SignedOp` by someone other than its signer, in the same entry. It signs what the
/// operation's own signature signs, so it fits no other entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approval {
    pub by: Id,
    pub signature: IdentitySignature,
}

impl Canonical for Approval {
    fn write(&self, w: &mut Writer) {
        w.raw(&self.by);
        self.signature.write(w);
    }

    fn read(r: &mut Reader) -> Result<Self> {
        Ok(Approval {
            by: r.array()?,
            signature: Canonical::read(r)?,
        })
    }
}

/// What both kinds of signed body sign: the place, the clear part, then the body's own bytes.
pub(crate) fn message(position: &Position, clear: &Clear, body: &[u8]) -> Vec<u8> {
    [&position.to_bytes()[..], &clear.to_bytes(), body].concat()
}

impl SignedOp {
    pub fn new(op: Op, by: Id, key: &IdentityKey, position: &Position, clear: &Clear) -> SignedOp {
        let signature = key.sign(OP, &message(position, clear, &Self::body(&op, &by)));
        SignedOp {
            op,
            by,
            signature,
            approvals: Vec::new(),
        }
    }

    /// Adds the approval of `by`, whose identity `key` is, in the place the operation was signed.
    pub fn approve(&mut self, by: Id, key: &IdentityKey, position: &Position, clear: &Clear) {
        let body = Self::body(&self.op, &self.by);
        let signature = key.sign(APPROVE, &message(position, clear, &body));
        self.approvals.push(Approval { by, signature });
    }

    /// Holds only if both halves of `approver` approved this operation in this place.
    pub fn verify_approval(
        &self,
        approval: &Approval,
        approver: &IdentityPublic,
        position: &Position,
        clear: &Clear,
    ) -> Result<()> {
        let body = Self::body(&self.op, &self.by);
        let message = message(position, clear, &body);
        verify_identity(approver, APPROVE, &message, &approval.signature)
    }

    /// Holds only if `signer`'s two halves both signed this operation in this place.
    pub fn verify(
        &self,
        signer: &IdentityPublic,
        position: &Position,
        clear: &Clear,
    ) -> Result<()> {
        let body = Self::body(&self.op, &self.by);
        verify_identity(
            signer,
            OP,
            &message(position, clear, &body),
            &self.signature,
        )
    }

    fn body(op: &Op, by: &Id) -> Vec<u8> {
        [&by[..], &op.to_bytes()].concat()
    }
}

impl Canonical for SignedOp {
    fn write(&self, w: &mut Writer) {
        self.op.write(w);
        w.raw(&self.by);
        self.signature.write(w);
        w.list(&self.approvals);
    }

    fn read(r: &mut Reader) -> Result<Self> {
        let op = SignedOp {
            op: Canonical::read(r)?,
            by: r.array()?,
            signature: Canonical::read(r)?,
            approvals: r.list()?,
        };
        if op.approvals.len() > MOST_APPROVALS {
            return Err(Error::Malformed);
        }
        Ok(op)
    }
}

/// What a payload's sealed part opens to.
// The plan freezes `Op(SignedOp)` unboxed, and a sealed part is opened one at a time.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sealed {
    Op(SignedOp),
    Changes(SignedChanges),
}

impl Canonical for Sealed {
    fn write(&self, w: &mut Writer) {
        match self {
            Sealed::Op(op) => {
                w.u8(0);
                op.write(w);
            }
            Sealed::Changes(changes) => {
                w.u8(1);
                changes.write(w);
            }
        }
    }

    fn read(r: &mut Reader) -> Result<Self> {
        match r.u8()? {
            0 => Ok(Sealed::Op(Canonical::read(r)?)),
            1 => Ok(Sealed::Changes(Canonical::read(r)?)),
            _ => Err(Error::Malformed),
        }
    }
}
