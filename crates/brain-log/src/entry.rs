use std::collections::HashMap;

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use sha2::{Digest, Sha256};

use crate::Refused;

pub const NOTE: u16 = 1;
pub const REMOVAL: u16 = 2;
pub const MEMBERSHIP: u16 = 3;

/// An Ed25519 public key: who wrote an entry, and a computer's name to the relay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Key(pub [u8; 32]);

/// The first 16 bytes of the hash of a workspace's genesis entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WorkspaceId(pub [u8; 16]);

/// One entry of one computer's log. Its payload is sealed (or, for membership, a plain record
/// holding only public keys and sealed parts), so nothing here reads a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub version: u16,
    pub workspace: WorkspaceId,
    pub author: Key,
    pub seq: u64,
    pub prev: [u8; 32],
    /// Unix milliseconds, never behind the latest clock its author has seen.
    pub clock: u64,
    pub epoch: u32,
    pub kind: u16,
    pub nonce: [u8; 24],
    pub payload: Vec<u8>,
    pub signature: [u8; 64],
}

fn put(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    out.extend_from_slice(bytes);
}

impl Entry {
    /// Every field but the signature, each length first, in the order of the struct.
    pub fn signed_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        put(&mut out, b"brain entry v1");
        put(&mut out, &self.version.to_be_bytes());
        put(&mut out, &self.workspace.0);
        put(&mut out, &self.author.0);
        put(&mut out, &self.seq.to_be_bytes());
        put(&mut out, &self.prev);
        put(&mut out, &self.clock.to_be_bytes());
        put(&mut out, &self.epoch.to_be_bytes());
        put(&mut out, &self.kind.to_be_bytes());
        put(&mut out, &self.nonce);
        put(&mut out, &self.payload);
        out
    }

    pub fn sign(&mut self, key: &SigningKey) {
        self.signature = key.sign(&self.signed_bytes()).to_bytes();
    }

    pub fn verify(&self) -> Result<(), Refused> {
        let key = VerifyingKey::from_bytes(&self.author.0).map_err(|_| Refused::BadSignature)?;
        key.verify_strict(
            &self.signed_bytes(),
            &Signature::from_bytes(&self.signature),
        )
        .map_err(|_| Refused::BadSignature)
    }

    pub fn hash(&self) -> [u8; 32] {
        let mut h = Sha256::new();
        h.update(self.signed_bytes());
        h.update(self.signature);
        h.finalize().into()
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = self.signed_bytes();
        out.extend_from_slice(&self.signature);
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Entry, Refused> {
        let mut at = 0;
        let mut take = || -> Result<&[u8], Refused> {
            let len = bytes
                .get(at..at + 4)
                .ok_or(Refused::BadChain)
                .map(|b| u32::from_be_bytes(b.try_into().unwrap()) as usize)?;
            let part = bytes.get(at + 4..at + 4 + len).ok_or(Refused::BadChain)?;
            at += 4 + len;
            Ok(part)
        };
        let fixed = |b: &[u8]| -> Result<Vec<u8>, Refused> { Ok(b.to_vec()) };
        if take()? != b"brain entry v1" {
            return Err(Refused::BadChain);
        }
        let n = |b: &[u8], len: usize| -> Result<Vec<u8>, Refused> {
            if b.len() == len {
                fixed(b)
            } else {
                Err(Refused::BadChain)
            }
        };
        let version = u16::from_be_bytes(n(take()?, 2)?.try_into().unwrap());
        let workspace = WorkspaceId(n(take()?, 16)?.try_into().unwrap());
        let author = Key(n(take()?, 32)?.try_into().unwrap());
        let seq = u64::from_be_bytes(n(take()?, 8)?.try_into().unwrap());
        let prev: [u8; 32] = n(take()?, 32)?.try_into().unwrap();
        let clock = u64::from_be_bytes(n(take()?, 8)?.try_into().unwrap());
        let epoch = u32::from_be_bytes(n(take()?, 4)?.try_into().unwrap());
        let kind = u16::from_be_bytes(n(take()?, 2)?.try_into().unwrap());
        let nonce: [u8; 24] = n(take()?, 24)?.try_into().unwrap();
        let payload = take()?.to_vec();
        let signature: [u8; 64] = bytes
            .get(at..)
            .filter(|s| s.len() == 64)
            .ok_or(Refused::BadChain)?
            .try_into()
            .unwrap();
        Ok(Entry {
            version,
            workspace,
            author,
            seq,
            prev,
            clock,
            epoch,
            kind,
            nonce,
            payload,
            signature,
        })
    }
}

/// The head of each author's log: the next entry must be the next sequence and name this hash.
#[derive(Debug, Default)]
pub struct Heads(HashMap<Key, (u64, [u8; 32])>);

impl Heads {
    pub fn extend(&mut self, e: &Entry) -> Result<(), Refused> {
        let (seq, hash) = self.0.get(&e.author).copied().unwrap_or((0, [0; 32]));
        if e.seq != seq + 1 || e.prev != hash {
            return Err(Refused::BadChain);
        }
        self.0.insert(e.author, (e.seq, e.hash()));
        Ok(())
    }

    pub fn head(&self, author: &Key) -> Option<(u64, [u8; 32])> {
        self.0.get(author).copied()
    }
}

/// Each author's receipt numbers must rise with their sequence.
#[derive(Debug, Default)]
pub struct Receipts(HashMap<Key, (u64, u64)>);

impl Receipts {
    pub fn accept(&mut self, author: &Key, seq: u64, receipt: u64) -> Result<(), Refused> {
        let held = self.0.get(author).copied();
        if held.is_some_and(|(s, r)| seq <= s || receipt < r) {
            return Err(Refused::BadChain);
        }
        self.0.insert(*author, (seq, receipt));
        Ok(())
    }
}

const AHEAD_MS: u64 = 300_000;

/// Whether `clock` runs more than five minutes past `reference`: the relay's own time when it
/// takes an entry, the relay's receipt time when a computer reads one. Never the reader's clock.
pub fn clock_ahead(clock: u64, reference: u64) -> bool {
    clock > reference.saturating_add(AHEAD_MS)
}

/// The next clock: the later of `now` and one past the latest clock seen.
pub fn next_clock(now: u64, seen: u64) -> u64 {
    now.max(seen + 1)
}
