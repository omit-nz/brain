//! The report a removed computer posts of what it deleted. It is that computer's own word, not
//! proof, and the relay reads it only sealed.

use crate::codec::{Canonical, Reader, Writer};
use crate::{
    EpochKey, Error, Id, IdentityKey, IdentityPublic, IdentitySignature, Result, open_payload,
    seal_payload, verify_identity,
};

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

impl Receipt {
    /// The receipt with `signature` replaced by `key`'s signature over every other field.
    pub fn sign(self, key: &IdentityKey) -> Receipt {
        let signature = key.sign(RECEIPT, &self.body());
        Receipt { signature, ..self }
    }

    /// Holds only if `signer`'s two halves both signed every field but the signature.
    pub fn verify(&self, signer: &IdentityPublic) -> Result<()> {
        verify_identity(signer, RECEIPT, &self.body(), &self.signature)
    }

    /// The receipt sealed under the key of `epoch` of its log in `org`, the epoch in front in the
    /// clear, so an owner knows which key opens it and the relay reads nothing else.
    pub fn seal(&self, org: Id, epoch: u32, key: &EpochKey) -> Vec<u8> {
        let sealed = seal_payload(key, &place(org, self.log, epoch), &self.to_bytes());
        [&epoch.to_be_bytes()[..], &sealed].concat()
    }

    /// Opens what `seal` made for `log` in `org` with the key `key` gives for its epoch. Its
    /// signature is the caller's to check, against the computer the log lists under `device`.
    pub fn open<'k>(
        org: Id,
        log: Id,
        sealed: &[u8],
        key: impl Fn(u32) -> Option<&'k EpochKey>,
    ) -> Result<Receipt> {
        let (epoch, sealed) = sealed.split_first_chunk::<4>().ok_or(Error::Malformed)?;
        let epoch = u32::from_be_bytes(*epoch);
        let key = key(epoch).ok_or(Error::Open)?;
        let plain = open_payload(key, &place(org, log, epoch), sealed)?;
        let receipt = Receipt::from_bytes(&plain)?;
        if receipt.log != log {
            return Err(Error::Open);
        }
        Ok(receipt)
    }

    /// What the signature covers: the encoding of the receipt without its last field.
    fn body(&self) -> Vec<u8> {
        let mut bytes = self.to_bytes();
        bytes.truncate(bytes.len() - self.signature.to_bytes().len());
        bytes
    }
}

/// What a sealed receipt is bound to: the domain, the organisation, the log and the epoch.
fn place(org: Id, log: Id, epoch: u32) -> Vec<u8> {
    [RECEIPT, &org, &log, &epoch.to_be_bytes()].concat()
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
