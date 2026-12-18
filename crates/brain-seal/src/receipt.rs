//! The report a removed computer posts of what it deleted. It is that computer's own word, not
//! proof, and the relay reads it only sealed.

use crate::codec::{Canonical, Reader, Writer};
use crate::{Id, IdentitySignature, Result};

/// The domain of a receipt's signature.
pub const RECEIPT: &[u8] = b"brain receipt v1";

/// What a removed computer did on a log: the files it deleted, left because they were its own or
/// changed since, and still waiting on a folder that is away. `accepted_ms` is when the person
/// first said yes to the deletion, none where nobody did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Receipt {
    pub device: Id,
    pub log: Id,
    pub removal_seq: u64,
    pub accepted_ms: Option<u64>,
    pub deleted: u32,
    pub left: u32,
    pub waiting: u32,
    pub at_ms: u64,
    pub signature: IdentitySignature,
}

impl Canonical for Receipt {
    fn write(&self, w: &mut Writer) {
        w.raw(&self.device)
            .raw(&self.log)
            .u64(self.removal_seq)
            .option(self.accepted_ms.as_ref(), |w, at| {
                w.u64(*at);
            })
            .u32(self.deleted)
            .u32(self.left)
            .u32(self.waiting)
            .u64(self.at_ms);
        self.signature.write(w);
    }

    fn read(r: &mut Reader) -> Result<Self> {
        Ok(Receipt {
            device: r.array()?,
            log: r.array()?,
            removal_seq: r.u64()?,
            accepted_ms: r.option(Reader::u64)?,
            deleted: r.u32()?,
            left: r.u32()?,
            waiting: r.u32()?,
            at_ms: r.u64()?,
            signature: Canonical::read(r)?,
        })
    }
}
