use ed25519_dalek::{Signer, SigningKey};
use sha2::{Digest, Sha256};

use crate::{Id, Reader, Refused, Wire};

const DOMAIN: &[u8] = b"brain entry v1";

/// The only entry layout there is.
pub const SUITE: u8 = 1;

/// One entry of a log. Its payload is opaque here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub suite: u8,
    pub org: Id,
    pub log: Id,
    pub seq: u64,
    pub prev: [u8; 32],
    pub epoch: u32,
    /// The owner set number a control entry was written under, and none on any other entry. Both
    /// signatures cover it and the relay reads it.
    pub owner_set: Option<u64>,
    /// The access key that signed, which is not the identity that wrote the payload.
    pub author: [u8; 32],
    /// The SHA-256 of every file blob the payload names, so the relay can refuse an entry whose
    /// blobs it does not hold.
    pub blobs: Vec<[u8; 32]>,
    pub payload: Vec<u8>,
    pub signature: [u8; 64],
}

impl Entry {
    /// The domain and every field before the payload: what a sealed payload is bound to.
    pub fn header_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        DOMAIN.to_vec().put(&mut out);
        self.suite.put(&mut out);
        self.org.put(&mut out);
        self.log.put(&mut out);
        self.seq.put(&mut out);
        self.prev.put(&mut out);
        self.epoch.put(&mut out);
        self.owner_set.put(&mut out);
        self.author.put(&mut out);
        self.blobs.put(&mut out);
        out
    }

    fn signed_bytes(&self) -> Vec<u8> {
        let mut out = self.header_bytes();
        self.payload.put(&mut out);
        out
    }

    /// Signs what the entry holds now; `author` is the caller's to set first.
    pub fn sign(&mut self, key: &SigningKey) {
        self.signature = key.sign(&self.signed_bytes()).to_bytes();
    }

    pub fn verify(&self) -> Result<(), Refused> {
        if self.suite != SUITE {
            return Err(Refused::Malformed);
        }
        crate::verify_raw(&self.author, &self.signed_bytes(), &self.signature)
    }

    pub fn hash(&self) -> [u8; 32] {
        Sha256::digest(self.to_bytes()).into()
    }
}

impl Wire for Entry {
    fn put(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.signed_bytes());
        self.signature.put(out);
    }

    fn take(r: &mut Reader<'_>) -> Result<Entry, Refused> {
        let domain: Vec<u8> = Wire::take(r)?;
        let suite = u8::take(r)?;
        if domain != DOMAIN || suite != SUITE {
            return Err(Refused::Malformed);
        }
        Ok(Entry {
            suite,
            org: Wire::take(r)?,
            log: Wire::take(r)?,
            seq: Wire::take(r)?,
            prev: Wire::take(r)?,
            epoch: Wire::take(r)?,
            owner_set: Wire::take(r)?,
            author: Wire::take(r)?,
            blobs: Wire::take(r)?,
            payload: Wire::take(r)?,
            signature: Wire::take(r)?,
        })
    }
}

record! {
    /// The last entry of a log a reader has taken; an empty log is all zeros.
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub struct Head {
        pub seq: u64,
        pub hash: [u8; 32],
    }
}

impl Head {
    /// Moves to `entry`, when it is the next one. Its signature, organisation and log are the
    /// caller's to check.
    pub fn extend(&mut self, entry: &Entry) -> Result<(), Refused> {
        if self.seq.checked_add(1) != Some(entry.seq) || entry.prev != self.hash {
            return Err(Refused::Conflict);
        }
        *self = Head {
            seq: entry.seq,
            hash: entry.hash(),
        };
        Ok(())
    }
}
