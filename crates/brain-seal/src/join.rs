//! The messages of joining that brain-seal signs and seals: the challenge an inviter signs, the
//! reveal a joiner seals to the approver's ephemeral key, the welcome the inviter signs and seals
//! to the joiner, and the proof of a good `done`. The relay sees none of their contents.

use crate::codec::{Canonical, Reader, Writer};
use crate::codes::{JoinCode, Number};
use crate::{Id, IdentityKey, IdentityPublic, IdentitySignature, Result, verify_identity};

/// The domain of an inviter's challenge.
pub const CHALLENGE: &[u8] = b"brain challenge v1";

/// The domain of an inviter's welcome.
pub const WELCOME: &[u8] = b"brain welcome v1";

/// The domain of a joiner's proof that it typed the finish code.
pub const DONE: &[u8] = b"brain done v1";

/// The approver's answer to a request: the inviter's public key, which the joiner checks against
/// the invite, the approver's number and the inviter's signature. It travels sealed to the
/// joiner's ephemeral key. Its fields and their widths are Task 10's, so none is public yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Challenge {
    _layout: (),
}

/// What a joiner reveals once the challenge verifies: the `Device` it will be listed as, the name
/// the person went by before, if any, and its number, which the commitment covers. Its fields are
/// Task 10's, so none is public yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reveal {
    _layout: (),
}

/// Where the team log stands when the inviter has added the joiner: its head, the joiner's identity
/// (`IdentityPublic::hash`) and the request number beside it, so an earlier welcome cannot be
/// replayed. A partner's welcome has its folder's head.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Welcome {
    pub team_seq: u64,
    pub team_hash: [u8; 32],
    /// `IdentityPublic::hash` of the joiner's identity, which does not cover the request number.
    pub joiner: [u8; 32],
    pub request: u64,
}

impl Canonical for Welcome {
    fn write(&self, w: &mut Writer) {
        w.u64(self.team_seq)
            .raw(&self.team_hash)
            .raw(&self.joiner)
            .u64(self.request);
    }

    fn read(r: &mut Reader) -> Result<Self> {
        Ok(Welcome {
            team_seq: r.u64()?,
            team_hash: r.array()?,
            joiner: r.array()?,
            request: r.u64()?,
        })
    }
}

/// A welcome and the inviter's signature over its encoding. It travels sealed to the joiner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedWelcome {
    pub welcome: Welcome,
    pub signature: IdentitySignature,
}

impl SignedWelcome {
    pub fn sign(welcome: Welcome, key: &IdentityKey) -> SignedWelcome {
        let signature = key.sign(WELCOME, &welcome.to_bytes());
        SignedWelcome { welcome, signature }
    }

    /// Holds only if `inviter`'s two halves both signed this welcome.
    pub fn verify(&self, inviter: &IdentityPublic) -> Result<()> {
        verify_identity(inviter, WELCOME, &self.welcome.to_bytes(), &self.signature)
    }
}

impl Canonical for SignedWelcome {
    fn write(&self, w: &mut Writer) {
        self.welcome.write(w);
        self.signature.write(w);
    }

    fn read(r: &mut Reader) -> Result<Self> {
        Ok(SignedWelcome {
            welcome: Canonical::read(r)?,
            signature: Canonical::read(r)?,
        })
    }
}

/// The joiner's proof that it typed the finish code, over the organisation, the request number,
/// the challenge's number and the finish code.
pub fn done_proof(
    key: &IdentityKey,
    org: Id,
    request: u64,
    number: &Number,
    finish: &JoinCode,
) -> IdentitySignature {
    let _ = (key, org, request, number, finish);
    todo!("Task 10")
}

/// Holds only if `joiner` made `proof` for this request and this finish code.
pub fn verify_done(
    joiner: &IdentityPublic,
    org: Id,
    request: u64,
    number: &Number,
    finish: &JoinCode,
    proof: &IdentitySignature,
) -> Result<()> {
    let _ = (joiner, org, request, number, finish, proof);
    todo!("Task 10")
}
