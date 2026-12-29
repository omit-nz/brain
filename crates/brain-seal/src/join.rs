//! The messages of joining that brain-seal signs and seals: the challenge an inviter signs, the
//! reveal a joiner seals to the approver's ephemeral key, the welcome the inviter signs, which is
//! sealed to the joiner, and the proof of a good `done`. The relay sees none of their contents.

use zeroize::Zeroizing;

use crate::codec::{Canonical, Reader, Writer};
use crate::codes::{
    JoinCode, JoinCodes, Number, SECRET_ROOM, check_name, commit, computer_name, join_codes,
};
use crate::{
    Device, Error, Id, IdentityKey, IdentityPublic, IdentitySignature, Result, WrapPublic,
    verify_identity,
};

/// The domain of an inviter's challenge.
pub const CHALLENGE: &[u8] = b"brain challenge v1";

/// The domain of an inviter's welcome.
pub const WELCOME: &[u8] = b"brain welcome v1";

/// The domain of a joiner's proof that it typed the finish code.
pub const DONE: &[u8] = b"brain done v1";

/// What a challenge answers: one request on one log, as the joiner sent it. The joiner holds its
/// own copy, so a challenge made for another request does not verify.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    pub org: Id,
    pub log: Id,
    pub request: u64,
    pub commitment: [u8; 32],
    /// The joiner's reply key, which the challenge is sealed to.
    pub reply: WrapPublic,
}

/// The approver's answer to a request: the inviter's public key, which the joiner checks against
/// the invite, the approver's reply key and number, and the inviter's signature over them and what
/// was asked. It travels sealed to the joiner's reply key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Challenge {
    pub inviter: IdentityPublic,
    /// The approver's one use key, which the reveal is sealed to.
    pub reply: WrapPublic,
    pub number: Number,
    pub signature: IdentitySignature,
}

/// The bytes the inviter signs, which hold the approver's number.
fn challenged(
    asked: &Asked,
    inviter: &IdentityPublic,
    reply: &WrapPublic,
    number: &Number,
) -> Zeroizing<Vec<u8>> {
    let mut w = Writer::with_capacity(SECRET_ROOM);
    w.raw(&asked.org)
        .raw(&asked.log)
        .u64(asked.request)
        .raw(&asked.commitment);
    asked.reply.write(&mut w);
    inviter.write(&mut w);
    reply.write(&mut w);
    number.write(&mut w);
    Zeroizing::new(w.into_bytes())
}

impl Challenge {
    pub fn sign(asked: &Asked, reply: WrapPublic, number: Number, key: &IdentityKey) -> Challenge {
        let inviter = key.public();
        let signature = key.sign(CHALLENGE, &challenged(asked, &inviter, &reply, &number));
        Challenge {
            inviter,
            reply,
            number,
            signature,
        }
    }

    /// Holds only if the identity is the one the invite names (`IdentityPublic::hash`) and it
    /// signed this answer to `asked`.
    pub fn verify(&self, asked: &Asked, invited: [u8; 32]) -> Result<()> {
        if self.inviter.hash() != invited {
            return Err(Error::Signature);
        }
        let signed = challenged(asked, &self.inviter, &self.reply, &self.number);
        verify_identity(&self.inviter, CHALLENGE, &signed, &self.signature)
    }
}

impl Canonical for Challenge {
    fn write(&self, w: &mut Writer) {
        self.inviter.write(w);
        self.reply.write(w);
        self.number.write(w);
        self.signature.write(w);
    }

    /// The signature follows the number, so the room is made first: a buffer that grew would
    /// leave the number behind.
    fn to_bytes(&self) -> Vec<u8> {
        let mut w = Writer::with_capacity(SECRET_ROOM);
        self.write(&mut w);
        w.into_bytes()
    }

    fn read(r: &mut Reader) -> Result<Self> {
        Ok(Challenge {
            inviter: Canonical::read(r)?,
            reply: Canonical::read(r)?,
            number: Canonical::read(r)?,
            signature: Canonical::read(r)?,
        })
    }
}

/// What a joiner reveals once the challenge verifies: the `Device` it will be listed as, the name
/// the person went by before, if any, and its number, which the commitment covers. It travels
/// sealed to the approver's reply key and is not signed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reveal {
    pub device: Device,
    pub old_name: Option<String>,
    pub number: Number,
}

impl Reveal {
    /// The codes of the request this reveal answers, once it is shown to be what was committed to
    /// before the approver's number existed, and to be of the key that opened the request. The
    /// codes are safe to compare with what a person types only after both, so there is no other
    /// way to them: a joiner checks its own reveal against its own request.
    pub fn check(&self, asked: &Asked, opener: &[u8; 32], approver: &Number) -> Result<JoinCodes> {
        let old = self.old_name.as_deref();
        if commit(&self.device, &asked.reply, old, &self.number) != asked.commitment {
            return Err(Error::Commitment);
        }
        if self.device.access != *opener {
            return Err(Error::Signature);
        }
        Ok(join_codes(
            asked.org,
            &self.device,
            &asked.reply,
            &self.number,
            approver,
        ))
    }
}

/// A reveal comes from whoever holds a ticket, so its names are checked as it is read: a computer
/// name `computer_name` would not change, and a person's name `check_name` takes.
impl Canonical for Reveal {
    fn write(&self, w: &mut Writer) {
        self.device.write(w);
        w.option(self.old_name.as_ref(), |w, name| {
            w.bytes(name.as_bytes());
        });
        self.number.write(w);
    }

    fn read(r: &mut Reader) -> Result<Self> {
        let reveal = Reveal {
            device: Canonical::read(r)?,
            old_name: r.option(Reader::string)?,
            number: Canonical::read(r)?,
        };
        let computer = &reveal.device.computer;
        if computer_name(computer, &[]) != *computer {
            return Err(Error::Malformed);
        }
        if let Some(name) = &reveal.old_name {
            check_name(name)?;
        }
        Ok(reveal)
    }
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

/// What a `done` signs.
fn done_message(
    org: Id,
    log: Id,
    request: u64,
    number: &Number,
    finish: &JoinCode,
) -> Zeroizing<Vec<u8>> {
    let mut w = Writer::with_capacity(128);
    w.raw(&org).raw(&log).u64(request);
    number.write(&mut w);
    w.bytes(finish.normalised().as_bytes());
    Zeroizing::new(w.into_bytes())
}

/// The joiner's proof that it typed the finish code, over the organisation, the log the request is
/// on, the request number, the approver's number and the finish code.
pub fn done_proof(
    key: &IdentityKey,
    org: Id,
    log: Id,
    request: u64,
    number: &Number,
    finish: &JoinCode,
) -> IdentitySignature {
    key.sign(DONE, &done_message(org, log, request, number, finish))
}

/// Holds only if `joiner` made `proof` for this request and this finish code.
pub fn verify_done(
    joiner: &IdentityPublic,
    org: Id,
    log: Id,
    request: u64,
    number: &Number,
    finish: &JoinCode,
    proof: &IdentitySignature,
) -> Result<()> {
    let message = done_message(org, log, request, number, finish);
    verify_identity(joiner, DONE, &message, proof)
}
