//! Joining: a new computer asks, an owner approves with two codes typed on the two computers.

use std::fmt;
use std::sync::{Condvar, Mutex};
use std::time::Duration;

use brain_seal::codes::{JoinCode, JoinCodes, Number, check_name, commit, computer_name};
use brain_seal::join::{Asked, Challenge, Reveal, SignedWelcome, Welcome, done_proof, verify_done};
use brain_seal::{
    Canonical, Device, DeviceSeed, FolderOp, Held, IdentityPublic, IdentitySignature, JoinSeed,
    Member, Op, Proposable, Role, Team, TeamOp, WrapCtx, WrapKind, WrapPublic, WrapSecret, unwrap,
    wrap,
};
use brain_wire::{
    Head, Id, JoinChallenge, JoinDone, JoinHold, JoinOpened, JoinRefuse, JoinRequest, JoinReveal,
    JoinState, JoinWelcome, Joins, Wire,
};
use zeroize::Zeroizing;

use crate::keys::{Access, Keys};
use crate::log::{Make, Relay, Roster, SyncError, commit_control, now_ms, pull};
use crate::state::State;
use crate::transport::{Offline, Transport};
use crate::waiter::{Waiter, Woken};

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

/// One join request that has not ended, as an owner lists them. The times are the relay's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenRequest {
    pub n: u64,
    pub opened_ms: u64,
    pub expires_ms: u64,
    /// Whether an owner has sent its challenge, so it cannot be opened again.
    pub answered: bool,
}

/// The team's open join requests. The relay lists none that is refused or has ended.
pub fn open_requests(
    transport: &dyn Transport,
    access: &Access,
    keys: &Keys,
) -> Result<Vec<OpenRequest>, JoinError> {
    let joins: Joins = relay(transport, access, keys.org, keys.org)
        .get("join")
        .map_err(refused)?;
    Ok(joins
        .open
        .into_iter()
        .map(|join| OpenRequest {
            n: join.n,
            opened_ms: join.opened_ms,
            expires_ms: join.expires_ms,
            answered: join.challenged.is_some(),
        })
        .collect())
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
    request: Request,
    whose: Option<Whose>,
    reveal: Option<Reveal>,
}

/// What an approver holds of one request, made again from a `Pending` after a restart.
struct Request {
    access: Access,
    org: Id,
    n: u64,
    seed: JoinSeed,
    asked: Asked,
    /// The key that opened the request.
    opener: [u8; 32],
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
        let access = Access {
            key: access.key.clone(),
            ticket: access.ticket.clone(),
        };
        let held = listed(transport, &access, keys.org, n)?;
        if held.challenged.is_some() {
            return Err(JoinError::Refused("the request was already answered"));
        }
        let asked = asked(keys.org, &held)?;
        Ok(Approving {
            request: Request {
                access,
                org: keys.org,
                n,
                seed: JoinSeed::random(),
                asked,
                opener: held.key,
            },
            whose: None,
            reveal: None,
        })
    }

    /// Says whose computer this is. `approve` without it is `Refused`.
    pub fn whose(&mut self, whose: Whose) {
        self.whose = Some(whose);
    }

    /// Answers with the inviter's signed challenge and returns the finish code to show.
    pub fn challenge(
        &mut self,
        transport: &dyn Transport,
        keys: &Keys,
    ) -> Result<JoinCode, JoinError> {
        let request = &self.request;
        let (_, reply) = request.seed.reply_key(request.org.0);
        let challenge = Challenge::sign(
            &request.asked,
            reply,
            request.number(),
            &keys.seed.identity(keys.org.0),
        );
        let sealed = seal(
            &request.asked.reply,
            WrapKind::Challenge,
            request.org,
            request.org,
            &challenge.to_bytes(),
        )?;
        request.tell(transport, "challenge", &JoinChallenge { sealed })?;
        let held = request.wait(transport, ANSWER_WAIT, |held| held.reveal.is_some())?;
        let (reveal, codes) = request.revealed(transport, &held)?;
        self.reveal = Some(reveal);
        Ok(codes.finish)
    }

    /// Takes the approve code typed here, commits `AddDevice` and a grant in each folder of that
    /// person, and sends the welcome. It returns once the new computer has proved it typed the
    /// finish code, and removes it again where it does not.
    pub fn approve(
        self,
        transport: &dyn Transport,
        state: &State,
        keys: &Keys,
        code: &str,
    ) -> Result<Approved, JoinError> {
        let request = self.request;
        let reveal = self.reveal.ok_or(JoinError::Refused("no reveal yet"))?;
        let whose = self.whose.ok_or(JoinError::Refused(
            "whose computer this is has not been said",
        ))?;
        let codes = reveal
            .check(&request.asked, &request.opener, &request.number())
            .map_err(|_| JoinError::Mismatch)?;
        if !codes.approve.matches(code) {
            request.refuse(transport)?;
            return Err(JoinError::Mismatch);
        }
        let team = request.team(transport, state, keys)?;
        let (person, name) = person(&team, whose)?;
        let add = Proposable::AddDevice {
            person,
            name,
            device: reveal.device.clone(),
        };
        if owners(&team) >= 2 {
            // Held first: a proposal for a request that has ended could not be welcomed.
            request.tell(transport, "hold", &JoinHold)?;
            let propose = TeamOp::Propose { ops: vec![add] };
            request.commit(transport, state, keys, keys.org, false, &|_| {
                Ok((Op::Team(propose.clone()), Vec::new()))
            })?;
            let proposal = request
                .team(transport, state, keys)?
                .pending()
                .into_iter()
                .find(|p| {
                    p.ops.iter().any(|op| {
                        matches!(op, Proposable::AddDevice { device, .. }
                            if device.id == reveal.device.id)
                    })
                })
                .ok_or(JoinError::Refused("the proposal did not take"))?
                .hash;
            return Ok(Approved::Waiting(Pending {
                request: request.n,
                ephemeral: request.seed,
                commitment: request.asked.commitment,
                proposal,
            }));
        }
        request.commit(transport, state, keys, keys.org, false, &|_| {
            let change = Op::Team(TeamOp::Change(add.clone()));
            Ok((change, vec![reveal.device.wrap.clone()]))
        })?;
        let welcome = request.admit(transport, state, keys, &reveal.device, &codes.finish)?;
        request.grant(transport, state, keys, person, &reveal.device)?;
        Ok(Approved::Welcome(welcome))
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
        let access = Access {
            key: access.key.clone(),
            ticket: access.ticket.clone(),
        };
        let held = match listed(transport, &access, keys.org, pending.request) {
            // A proposal nobody can be welcomed by is taken back.
            Err(JoinError::Expired) => {
                withdraw(transport, state, &access, keys, pending.proposal)?;
                return Err(JoinError::Expired);
            }
            held => held?,
        };
        let mut asked = asked(keys.org, &held)?;
        // What was first seen, not what the relay says now.
        asked.commitment = pending.commitment;
        let request = Request {
            access,
            org: keys.org,
            n: pending.request,
            seed: pending.ephemeral,
            asked,
            opener: held.key,
        };
        let (reveal, codes) = request.revealed(transport, &held)?;
        let team = request.team(transport, state, keys)?;
        let computer = team
            .computers()
            .into_iter()
            .find(|c| c.device == reveal.device)
            .ok_or(JoinError::Refused("a second owner has not approved yet"))?;
        // What an earlier try got done is not done again: the relay takes each step once.
        let welcome = if computer.confirmed {
            request.welcomed(state, keys, &reveal.device)?
        } else if held.welcome.is_some() {
            request.confirm(transport, state, keys, &reveal.device, &codes.finish)?;
            request.welcomed(state, keys, &reveal.device)?
        } else {
            request.admit(transport, state, keys, &reveal.device, &codes.finish)?
        };
        request.grant(transport, state, keys, computer.person, &reveal.device)?;
        Ok(welcome)
    }
}

/// One control commit on `log`, pulled first, and made again where another computer wrote
/// meanwhile.
fn control(
    transport: &dyn Transport,
    state: &State,
    access: &Access,
    keys: &Keys,
    log: Id,
    rotate: bool,
    make: &Make<'_>,
) -> Result<(), SyncError> {
    let mut tries = 0;
    loop {
        // A folder's files are not taken as applied here: the folder's own pass does that.
        let done = pull(state, transport, access, log, keys)
            .and_then(|_| commit_control(state, transport, access, log, keys, rotate, make));
        tries += 1;
        match done {
            Err(SyncError::Conflict) if tries < TRIES => {}
            done => return done.map(drop),
        }
    }
}

/// Takes `proposal` back, where the team log still waits on it.
fn withdraw(
    transport: &dyn Transport,
    state: &State,
    access: &Access,
    keys: &Keys,
    proposal: [u8; 32],
) -> Result<(), JoinError> {
    pull(state, transport, access, keys.org, keys).map_err(refused)?;
    let team = crate::log::team(state, keys).map_err(refused)?;
    if !team.is_some_and(|team| team.pending().iter().any(|p| p.hash == proposal)) {
        return Ok(());
    }
    let back = TeamOp::Withdraw {
        proposals: vec![proposal],
    };
    control(transport, state, access, keys, keys.org, false, &|_| {
        Ok((Op::Team(back.clone()), Vec::new()))
    })
    .map_err(refused)
}

impl Request {
    fn number(&self) -> Number {
        Number::for_request(&self.seed, self.org.0, self.org.0, self.n)
    }

    fn tell(
        &self,
        transport: &dyn Transport,
        step: &str,
        body: &impl Wire,
    ) -> Result<(), JoinError> {
        relay(transport, &self.access, self.org, self.org)
            .tell(&format!("join/{}/{step}", self.n), body)
            .map_err(refused)
    }

    fn refuse(&self, transport: &dyn Transport) -> Result<(), JoinError> {
        self.tell(transport, "refuse", &JoinRefuse)
    }

    /// Reads the request with a pause between reads until `there` holds or it ends. The relay
    /// is not trusted to end it: `limit` bounds the wait by this computer's clock, and a relay
    /// that does not answer is asked again until then.
    fn wait(
        &self,
        transport: &dyn Transport,
        limit: Duration,
        there: impl Fn(&JoinState) -> bool,
    ) -> Result<JoinState, JoinError> {
        let pause = Pause::default();
        let limit = u64::try_from(limit.as_millis()).unwrap_or(u64::MAX);
        let until = now_ms().saturating_add(limit);
        loop {
            let ended = match listed(transport, &self.access, self.org, self.n) {
                Ok(held) if there(&held) => return Ok(held),
                Ok(held) if now_ms() >= held.expires_ms.saturating_add(SKEW_MS) => {
                    return Err(JoinError::Expired);
                }
                Ok(_) => JoinError::Expired,
                Err(JoinError::Offline(offline)) => offline.into(),
                Err(other) => return Err(other),
            };
            if now_ms() >= until {
                return Err(ended);
            }
            pause.wait(Some(PAUSE));
        }
    }

    /// The reveal, checked against what was asked. One that does not check ends the request.
    fn revealed(
        &self,
        transport: &dyn Transport,
        held: &JoinState,
    ) -> Result<(Reveal, JoinCodes), JoinError> {
        let sealed = &held.reveal.as_ref().ok_or(JoinError::Expired)?.sealed;
        let (secret, _) = self.seed.reply_key(self.org.0);
        let checked = open(&secret, WrapKind::Reveal, self.org, self.org, sealed)
            .ok()
            .and_then(|plain| Reveal::from_bytes(&plain).ok())
            .and_then(|reveal| {
                let codes = reveal
                    .check(&self.asked, &self.opener, &self.number())
                    .ok()?;
                Some((reveal, codes))
            });
        match checked {
            Some(checked) => Ok(checked),
            None => {
                self.refuse(transport)?;
                Err(JoinError::Mismatch)
            }
        }
    }

    /// The team as its log now stands, pulled and taken as applied: it holds no file.
    fn team(
        &self,
        transport: &dyn Transport,
        state: &State,
        keys: &Keys,
    ) -> Result<Team, JoinError> {
        let pulled = pull(state, transport, &self.access, keys.org, keys).map_err(refused)?;
        state
            .written(keys.org, &[], Some(pulled.cursor))
            .map_err(|_| STORE)?;
        crate::log::team(state, keys)
            .map_err(refused)?
            .ok_or(JoinError::Refused("the team log has not been read"))
    }

    fn commit(
        &self,
        transport: &dyn Transport,
        state: &State,
        keys: &Keys,
        log: Id,
        rotate: bool,
        make: &Make<'_>,
    ) -> Result<(), JoinError> {
        control(transport, state, &self.access, keys, log, rotate, make).map_err(refused)
    }

    /// A grant in each folder held here that lists another computer of `person`, with the rights
    /// that one has. A folder this computer cannot write now is left to the owner's next pass.
    fn grant(
        &self,
        transport: &dyn Transport,
        state: &State,
        keys: &Keys,
        person: [u8; 16],
        device: &Device,
    ) -> Result<(), JoinError> {
        let team = self.team(transport, state, keys)?;
        let theirs: Vec<[u8; 16]> = team
            .computers()
            .into_iter()
            .filter(|c| c.person == person && c.device.id != device.id)
            .map(|c| c.device.id)
            .collect();
        for (log, _) in state.folders().map_err(|_| STORE)? {
            let make = |roster: &Roster| {
                let Roster::Folder(folder) = roster else {
                    return Err(SyncError::Refused(400));
                };
                let like = folder
                    .members()
                    .into_iter()
                    .find(|m| {
                        theirs.contains(&m.device) && !matches!(m.right, Held::Removed { .. })
                    })
                    .ok_or(SyncError::Removed)?;
                let member = Member {
                    device: device.id,
                    computer: device.computer.clone(),
                    identity: device.identity.clone(),
                    wrap: device.wrap.clone(),
                    access: device.access,
                    right: like.right,
                    not_after: like.not_after,
                };
                let op = Op::Folder(FolderOp::Grant { member });
                Ok((op, vec![device.wrap.clone()]))
            };
            // `Removed` says the person has no computer in this folder, and 403 that this one
            // may not write its members: either way there is nothing to grant from here.
            match control(transport, state, &self.access, keys, log, false, &make) {
                Ok(()) | Err(SyncError::Removed | SyncError::Refused(403)) => {}
                Err(_) => {
                    return Err(JoinError::Refused(
                        "the computer joined, but a folder could not be shared with it",
                    ));
                }
            }
        }
        Ok(())
    }

    /// What a welcome to `device` says now.
    fn welcomed(&self, state: &State, keys: &Keys, device: &Device) -> Result<Welcome, JoinError> {
        let head = state
            .high_water(keys.org)
            .map_err(|_| STORE)?
            .ok_or(STORE)?;
        Ok(Welcome {
            team_seq: head.seq,
            team_hash: head.hash,
            joiner: device.identity.hash(),
            request: self.n,
        })
    }

    /// Welcomes a computer the team now lists and waits for its proof. One that cannot be
    /// welcomed is removed again.
    fn admit(
        &self,
        transport: &dyn Transport,
        state: &State,
        keys: &Keys,
        device: &Device,
        finish: &JoinCode,
    ) -> Result<Welcome, JoinError> {
        let sent = self.welcomed(state, keys, device).and_then(|welcome| {
            let signed = SignedWelcome::sign(welcome, &keys.seed.identity(keys.org.0));
            let sealed = seal(
                &device.wrap,
                WrapKind::Welcome,
                self.org,
                self.org,
                &signed.to_bytes(),
            )?;
            self.tell(transport, "welcome", &JoinWelcome { sealed })?;
            Ok(welcome)
        });
        match sent {
            Ok(welcome) => {
                self.confirm(transport, state, keys, device, finish)?;
                Ok(welcome)
            }
            Err(error) => {
                self.remove(transport, state, keys, device)?;
                Err(error)
            }
        }
    }

    /// Takes a computer back and changes the log's key.
    fn remove(
        &self,
        transport: &dyn Transport,
        state: &State,
        keys: &Keys,
        device: &Device,
    ) -> Result<(), JoinError> {
        let remove = TeamOp::Change(Proposable::RemoveDevice { device: device.id });
        self.commit(transport, state, keys, keys.org, true, &|_| {
            Ok((Op::Team(remove.clone()), Vec::new()))
        })
    }

    /// Waits for the new computer's proof. A good one is answered by `Confirm`; with none, or a
    /// wrong one, the computer is removed at once.
    fn confirm(
        &self,
        transport: &dyn Transport,
        state: &State,
        keys: &Keys,
        device: &Device,
        finish: &JoinCode,
    ) -> Result<(), JoinError> {
        let proved = self
            .wait(transport, DONE_WAIT, |held| held.done.is_some())
            .and_then(|held| {
                let proof = held.done.ok_or(JoinError::Expired)?.proof;
                let proof =
                    IdentitySignature::from_bytes(&proof).map_err(|_| JoinError::Mismatch)?;
                let (org, number) = (self.org.0, self.number());
                verify_done(&device.identity, org, org, self.n, &number, finish, &proof)
                    .map_err(|_| JoinError::Mismatch)
            });
        match proved {
            Ok(()) => {
                let confirm = TeamOp::Confirm { device: device.id };
                self.commit(transport, state, keys, keys.org, false, &|_| {
                    Ok((Op::Team(confirm.clone()), Vec::new()))
                })
            }
            Err(error) => {
                self.remove(transport, state, keys, device)?;
                Err(error)
            }
        }
    }
}

/// The longest an approver waits for a reveal, and for a proof, by its own clock: the relay ends
/// an unanswered request after 30 minutes and an answered one after 10.
const ANSWER_WAIT: Duration = Duration::from_secs(31 * 60);
const DONE_WAIT: Duration = Duration::from_secs(15 * 60);

/// How often a control commit is made again where the log moved on.
const TRIES: u32 = 5;

/// The owners as the team's rules count them: an owner with a confirmed computer to act from.
fn owners(team: &Team) -> usize {
    let computers = team.computers();
    team.people()
        .iter()
        .filter(|p| p.role == Role::Owner)
        .filter(|p| computers.iter().any(|c| c.person == p.id && c.confirmed))
        .count()
}

/// How long an approver waits between two reads of a request.
const PAUSE: Duration = Duration::from_secs(1);

/// The waiter of an approver's reads. Nothing wakes it early: the request's end bounds the loop.
#[derive(Default)]
struct Pause {
    woken: Mutex<bool>,
    wake: Condvar,
}

impl Waiter for Pause {
    fn wait(&self, timeout: Option<Duration>) -> Woken {
        let timeout = timeout.unwrap_or(PAUSE);
        let woken = self.woken.lock().expect("no holder panics");
        let (mut woken, _) = self
            .wake
            .wait_timeout_while(woken, timeout, |woken| !*woken)
            .expect("no holder panics");
        if std::mem::take(&mut *woken) {
            Woken::Signalled
        } else {
            Woken::TimedOut
        }
    }

    fn wake(&self) {
        *self.woken.lock().expect("no holder panics") = true;
        self.wake.notify_one();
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

/// Request `n` as an owner reads it, while it lives.
fn listed(
    transport: &dyn Transport,
    access: &Access,
    org: Id,
    n: u64,
) -> Result<JoinState, JoinError> {
    let joins: Joins = relay(transport, access, org, org)
        .get("join")
        .map_err(refused)?;
    let held = joins.open.into_iter().find(|join| join.n == n);
    held.ok_or(JoinError::Expired)
}

fn asked(org: Id, held: &JoinState) -> Result<Asked, JoinError> {
    let reply = <[u8; 1216]>::try_from(held.request.reply.as_slice())
        .map_err(|_| JoinError::Refused("the request's key is not one"))?;
    Ok(Asked {
        org: org.0,
        log: org.0,
        request: held.n,
        commitment: held.request.commitment,
        reply: WrapPublic(Box::new(reply)),
    })
}

/// The id and name `AddDevice` carries for `whose`.
fn person(team: &Team, whose: Whose) -> Result<([u8; 16], String), JoinError> {
    match whose {
        Whose::Existing(id) => team
            .people()
            .into_iter()
            .find(|p| p.id == id)
            .map(|p| (p.id, p.name))
            .ok_or(JoinError::Refused("the team holds no such person")),
        Whose::New(name) => {
            check_name(&name).map_err(|_| JoinError::Refused("not a person's name"))?;
            Ok((random(), name))
        }
    }
}
