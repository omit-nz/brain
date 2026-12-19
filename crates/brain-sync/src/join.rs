//! Joining: a new computer asks, an owner approves with two codes typed on the two computers.

use std::fmt;

use brain_seal::codes::{JoinCode, JoinCodes, Number, commit, computer_name};
use brain_seal::join::{Asked, Challenge, Reveal, SignedWelcome, Welcome, done_proof};
use brain_seal::{
    Canonical, Device, DeviceSeed, IdentityPublic, JoinSeed, WrapCtx, WrapKind, WrapPublic,
    WrapSecret, unwrap, wrap,
};
use brain_wire::{Head, Id, JoinDone, JoinOpened, JoinRequest, JoinReveal, JoinState};
use zeroize::Zeroizing;

use crate::keys::{Access, Keys};
use crate::log::{Relay, SyncError, now_ms};
use crate::state::State;
use crate::transport::{Offline, Transport};

/// What an invite says, as one pasted string. `log` names a partner's folder; `inviter` is
/// `IdentityPublic::hash` of the inviter's identity, which the challenge carries. It does not print
/// its ticket.
#[derive(Clone, PartialEq, Eq)]
pub struct Invite {
    pub relay: String,
    pub org: Id,
    pub log: Option<Id>,
    pub ticket: String,
    pub inviter: [u8; 32],
    pub genesis: [u8; 32],
}

impl fmt::Debug for Invite {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Invite")
            .field("relay", &self.relay)
            .field("org", &self.org)
            .field("log", &self.log)
            .field("ticket", &"<ticket>")
            .field("inviter", &self.inviter)
            .field("genesis", &self.genesis)
            .finish()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum JoinError {
    #[error("the relay could not be reached")]
    Offline(#[from] Offline),
    #[error("the request has ended")]
    Expired,
    #[error("the codes do not match")]
    Mismatch,
    #[error("the inviter's challenge is not the invite's")]
    NotTheInviter,
    #[error("{0}")]
    Refused(&'static str),
}

/// A computer joining. No `Debug`: it holds a seed and the codes.
pub struct Joining {
    access: Access,
    org: Id,
    log: Id,
    n: u64,
    seed: DeviceSeed,
    inviter: [u8; 32],
    device: Device,
    number: Number,
    reply: WrapPublic,
    reply_secret: WrapSecret,
    commitment: [u8; 32],
    /// The inviter's identity and number, once its challenge verified and was answered.
    answered: Option<(IdentityPublic, Number)>,
}

/// Where a joining computer's request stands. No `Debug` or `Clone`: it holds a code.
pub enum Polled {
    Waiting,
    /// The approver has answered: the code to show, which the approver types.
    Challenged {
        approve_code: JoinCode,
    },
    Welcomed,
}

impl Joining {
    /// Opens a request on the relay with a new seed and the name the computer will go by.
    pub fn start(
        transport: &dyn Transport,
        invite: &Invite,
        seed: DeviceSeed,
        name: &str,
    ) -> Result<Joining, JoinError> {
        // The relay takes join requests on the team log alone.
        if invite.log.is_some() {
            return Err(JoinError::Refused(
                "joining one folder is not supported yet",
            ));
        }
        let (org, log) = (invite.org, invite.org);
        let access = Access {
            key: seed.access(org.0),
            ticket: invite.ticket.clone(),
        };
        let device = Device {
            id: random(),
            computer: computer_name(name, &[]),
            identity: seed.identity(org.0).public(),
            wrap: seed.wrap_key(org.0).1,
            access: access.key.verifying_key().to_bytes(),
        };
        let number = Number::random();
        let (reply_secret, reply) = JoinSeed::random().reply_key(org.0);
        let commitment = commit(&device, &reply, None, &number);
        let request = JoinRequest {
            commitment,
            reply: reply.0.to_vec(),
        };
        let opened: JoinOpened = relay(transport, &access, org, log)
            .post("join", &request)
            .map_err(refused)?;
        Ok(Joining {
            access,
            org,
            log,
            n: opened.n,
            seed,
            inviter: invite.inviter,
            device,
            number,
            reply,
            reply_secret,
            commitment,
            answered: None,
        })
    }

    pub fn poll(&mut self, transport: &dyn Transport) -> Result<Polled, JoinError> {
        let held = self.held(transport)?;
        if self.answered.is_none() {
            let Some(challenged) = &held.challenged else {
                return Ok(Polled::Waiting);
            };
            let revealed = held.reveal.is_some();
            self.answer(transport, &challenged.challenge.sealed, revealed)?;
        }
        if held.welcome.is_some() {
            return Ok(Polled::Welcomed);
        }
        Ok(Polled::Challenged {
            approve_code: self.codes()?.approve,
        })
    }

    /// Takes the finish code the approver shows and reads the welcome. Nothing is pulled before.
    pub fn finish(
        self,
        transport: &dyn Transport,
        state: &State,
        code: &str,
    ) -> Result<Welcome, JoinError> {
        let codes = self.codes()?;
        if !codes.finish.matches(code) {
            return Err(JoinError::Mismatch);
        }
        let held = self.held(transport)?;
        // The relay ends a request by its own clock; this one, with a minute between them, holds
        // it to that.
        if now_ms() >= held.expires_ms.saturating_add(SKEW_MS) {
            return Err(JoinError::Expired);
        }
        let sealed = held.welcome.ok_or(NOT_WELCOMED)?.sealed;
        let (secret, _) = self.seed.wrap_key(self.org.0);
        let plain = open(&secret, WrapKind::Welcome, self.org, self.log, &sealed)?;
        let signed = SignedWelcome::from_bytes(&plain).map_err(|_| BAD_WELCOME)?;
        let (inviter, number) = self.answered.as_ref().ok_or(NOT_WELCOMED)?;
        signed
            .verify(inviter)
            .map_err(|_| JoinError::NotTheInviter)?;
        let welcome = signed.welcome;
        if welcome.joiner != self.device.identity.hash() || welcome.request != self.n {
            return Err(BAD_WELCOME);
        }
        let proof = done_proof(
            &self.seed.identity(self.org.0),
            self.org.0,
            self.log.0,
            self.n,
            number,
            &codes.finish,
        );
        let done = JoinDone {
            proof: proof.to_bytes(),
        };
        relay(transport, &self.access, self.org, self.log)
            .tell(&format!("join/{}/done", self.n), &done)
            .map_err(refused)?;
        // The team's history must run through this head from the first pull on.
        let head = Head {
            seq: welcome.team_seq,
            hash: welcome.team_hash,
        };
        state
            .raise_high_water(self.log, head)
            .map_err(|_| JoinError::Refused("the sync state could not be written"))?;
        Ok(welcome)
    }
}

impl Joining {
    /// The request as the relay holds it, while it lives.
    fn held(&self, transport: &dyn Transport) -> Result<JoinState, JoinError> {
        let held: JoinState = relay(transport, &self.access, self.org, self.log)
            .get(&format!("join/{}", self.n))
            .map_err(refused)?;
        if held.refused {
            return Err(JoinError::Refused("the request was refused"));
        }
        Ok(held)
    }

    fn asked(&self) -> Asked {
        Asked {
            org: self.org.0,
            log: self.log.0,
            request: self.n,
            commitment: self.commitment,
            reply: self.reply.clone(),
        }
    }

    /// Verifies the challenge against the invite and only then reveals. `revealed` says the relay
    /// holds the reveal already, so only its reply was lost.
    fn answer(
        &mut self,
        transport: &dyn Transport,
        sealed: &[u8],
        revealed: bool,
    ) -> Result<(), JoinError> {
        let plain = open(
            &self.reply_secret,
            WrapKind::Challenge,
            self.org,
            self.log,
            sealed,
        )
        .map_err(|_| JoinError::NotTheInviter)?;
        let challenge = Challenge::from_bytes(&plain).map_err(|_| JoinError::NotTheInviter)?;
        challenge
            .verify(&self.asked(), self.inviter)
            .map_err(|_| JoinError::NotTheInviter)?;
        if !revealed {
            let reveal = Reveal {
                device: self.device.clone(),
                old_name: None,
                number: self.number.clone(),
            };
            let sealed = seal(
                &challenge.reply,
                WrapKind::Reveal,
                self.org,
                self.log,
                &reveal.to_bytes(),
            )?;
            relay(transport, &self.access, self.org, self.log)
                .tell(&format!("join/{}/reveal", self.n), &JoinReveal { sealed })
                .map_err(refused)?;
        }
        self.answered = Some((challenge.inviter, challenge.number));
        Ok(())
    }

    fn codes(&self) -> Result<JoinCodes, JoinError> {
        let (_, approver) = self.answered.as_ref().ok_or(NOT_WELCOMED)?;
        let reveal = Reveal {
            device: self.device.clone(),
            old_name: None,
            number: self.number.clone(),
        };
        reveal
            .check(&self.asked(), &self.device.access, approver)
            .map_err(|_| JoinError::Mismatch)
    }
}

/// Whose computer is joining, as the owner says in the window that takes the code. Nothing the
/// joiner sends decides it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Whose {
    /// A person the team already holds, by id.
    Existing(brain_seal::Id),
    /// Someone new, by the name the team will know them by.
    New(String),
}

/// An owner approving a request.
pub struct Approving {
    _state: (),
}

/// What an approval needs again after a restart, and all the secret store keeps of it: the request
/// number, the join seed its reply key and number are made from, the request's commitment, which
/// the reveal is checked against again, and the proposal that waits, to withdraw it if the request
/// ends first. Only a team log request waits for a second owner, so it
/// names no log. No `Debug` or `Clone`: it holds a seed.
#[non_exhaustive]
pub struct Pending {
    pub request: u64,
    pub ephemeral: JoinSeed,
    pub commitment: [u8; 32],
    pub proposal: [u8; 32],
}

/// The version of a `Pending`'s bytes.
const PENDING: u8 = 1;

impl Pending {
    /// For the secret store: the version, the request number big endian, the seed, the
    /// commitment and the proposal's hash, 105 bytes.
    pub fn to_bytes(&self) -> Zeroizing<Vec<u8>> {
        let mut out = Zeroizing::new(Vec::with_capacity(1 + 8 + 32 + 32 + 32));
        out.push(PENDING);
        out.extend_from_slice(&self.request.to_be_bytes());
        out.extend_from_slice(&*self.ephemeral.to_bytes());
        out.extend_from_slice(&self.commitment);
        out.extend_from_slice(&self.proposal);
        out
    }

    /// Refuses a version it does not know, and any other length.
    pub fn from_bytes(bytes: &[u8]) -> Result<Pending, JoinError> {
        let bad = || JoinError::Refused("not a waiting approval of this version");
        let (&version, rest) = bytes.split_first().ok_or_else(bad)?;
        let (request, rest) = rest.split_first_chunk::<8>().ok_or_else(bad)?;
        let (seed, rest) = rest.split_first_chunk::<32>().ok_or_else(bad)?;
        let (commitment, rest) = rest.split_first_chunk::<32>().ok_or_else(bad)?;
        let proposal = rest.try_into().map_err(|_| bad())?;
        if version != PENDING {
            return Err(bad());
        }
        Ok(Pending {
            request: u64::from_be_bytes(*request),
            ephemeral: JoinSeed::from_bytes(seed),
            commitment: *commitment,
            proposal,
        })
    }
}

/// Where an approval ends: the welcome sent, or, where a second owner must say yes, a request held
/// for 24 hours.
pub enum Approved {
    Welcome(Welcome),
    Waiting(Pending),
}

impl Approving {
    /// Opens request `n`, which the joiner made. The inviter signs with the identity `keys` hold.
    pub fn open(
        transport: &dyn Transport,
        access: &Access,
        keys: &Keys,
        n: u64,
    ) -> Result<Approving, JoinError> {
        let _ = (transport, access, keys, n);
        todo!("Task 10")
    }

    /// Says whose computer this is. `approve` without it is `Refused`.
    pub fn whose(&mut self, whose: Whose) {
        let _ = whose;
        todo!("Task 10")
    }

    /// Answers with the inviter's signed challenge and returns the finish code to show.
    pub fn challenge(
        &mut self,
        transport: &dyn Transport,
        keys: &Keys,
    ) -> Result<JoinCode, JoinError> {
        let _ = (transport, keys);
        todo!("Task 10")
    }

    /// Takes the approve code typed here, commits `AddDevice` and a grant in each folder of that
    /// person, and sends the welcome.
    pub fn approve(
        self,
        transport: &dyn Transport,
        state: &State,
        keys: &Keys,
        code: &str,
    ) -> Result<Approved, JoinError> {
        let _ = (transport, state, keys, code);
        todo!("Task 10")
    }

    /// Sends the welcome once the `AddDevice` is approved, across a restart: the relay is reached
    /// with `access` and the welcome is signed with the identity `keys` hold.
    pub fn resume(
        transport: &dyn Transport,
        state: &State,
        access: &Access,
        keys: &Keys,
        pending: Pending,
    ) -> Result<Welcome, JoinError> {
        let _ = (transport, state, access, keys, pending);
        todo!("Task 10")
    }
}

/// How far two clocks may be apart.
const SKEW_MS: u64 = 60_000;

const NOT_WELCOMED: JoinError = JoinError::Refused("the approver has not answered yet");
const BAD_WELCOME: JoinError = JoinError::Refused("the welcome is not for this request");
const STORE: JoinError = JoinError::Refused("the sync state could not be read or written");

fn relay<'a>(transport: &'a dyn Transport, access: &'a Access, org: Id, log: Id) -> Relay<'a> {
    Relay {
        transport,
        access,
        org,
        log,
    }
}

fn refused(error: SyncError) -> JoinError {
    match error {
        SyncError::Offline => Offline.into(),
        SyncError::Refused(410) => JoinError::Expired,
        SyncError::ClockWrong => JoinError::Refused("this computer's clock is wrong"),
        SyncError::TicketExpired => JoinError::Refused("the ticket has expired"),
        SyncError::Conflict => JoinError::Refused("the log moved on: try again"),
        SyncError::Forked => JoinError::Refused("the relay changed a history already seen"),
        SyncError::Removed => JoinError::Refused("this computer was removed"),
        SyncError::Store(_) => STORE,
        SyncError::Refused(_) => JoinError::Refused("the relay refused"),
    }
}

fn random() -> [u8; 16] {
    let mut id = [0; 16];
    getrandom::fill(&mut id).expect("the system has randomness");
    id
}

fn context(kind: WrapKind, org: Id, log: Id) -> WrapCtx {
    WrapCtx {
        kind,
        org: org.0,
        log: log.0,
        epoch: 0,
    }
}

fn seal(
    to: &WrapPublic,
    kind: WrapKind,
    org: Id,
    log: Id,
    plain: &[u8],
) -> Result<Vec<u8>, JoinError> {
    wrap(to, &context(kind, org, log), plain)
        .map_err(|_| JoinError::Refused("the other side's key is not one"))
}

fn open(
    secret: &WrapSecret,
    kind: WrapKind,
    org: Id,
    log: Id,
    sealed: &[u8],
) -> Result<Zeroizing<Vec<u8>>, JoinError> {
    unwrap(secret, &context(kind, org, log), sealed)
        .map_err(|_| JoinError::Refused("a message of this join does not open"))
}
