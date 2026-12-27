//! Joining: a new computer asks, an owner approves with two codes typed on the two computers.

use std::fmt;
use std::time::Duration;

use brain_seal::codes::{JoinCode, JoinCodes, Number, check_name, commit, computer_name};
use brain_seal::join::{Asked, Challenge, Reveal, SignedWelcome, Welcome, done_proof, verify_done};
use brain_seal::{
    Canonical, Device, DeviceSeed, IdentityPublic, IdentitySignature, JoinSeed, Op, Proposable,
    Team, TeamOp, WrapCtx, WrapKind, WrapPublic, WrapSecret, unwrap, wrap,
};
use brain_wire::{
    Head, Id, JoinChallenge, JoinDone, JoinHold, JoinOpened, JoinRefuse, JoinRequest, JoinReveal,
    JoinState, JoinWelcome, Joins, Wire,
};
use zeroize::Zeroizing;

use crate::keys::{Access, Keys};
use crate::log::{MOST, Make, Relay, Roster, SyncError, TRIES, commit_control, now_ms, pull};
use crate::state::State;
use crate::team::{Party, grant_joined, random_id, read_team};
use crate::transport::{Offline, Transport};
use crate::waiter::Waiter;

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
    #[error("the team has another person of that name")]
    NameTaken,
    #[error("the join failed, and the computer {0} may still be listed in the team")]
    MayRemain(String),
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
            id: random_id(),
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

    /// Whether `code` is the finish code, so that a mistyped one is typed again before `finish`
    /// ends the join.
    pub fn finishes(&self, code: &str) -> bool {
        self.codes().is_ok_and(|codes| codes.finish.matches(code))
    }

    /// Takes the finish code the approver shows, reads the welcome and sends the proof. Nothing is
    /// pulled before. After any error but `Expired` it can be called again.
    pub fn finish(
        &self,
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
        // it to that. One whose proof is in is finished, and no time ends it.
        if held.done.is_none() && now_ms() >= held.expires_ms.saturating_add(SKEW_MS) {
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
        // The team's history must run through this head from the first pull on.
        let head = Head {
            seq: welcome.team_seq,
            hash: welcome.team_hash,
        };
        state
            .raise_high_water(self.log, head)
            .map_err(|_| JoinError::Refused("the sync state could not be written"))?;
        // Where only the reply was lost, the relay has the proof and takes it once.
        if held.done.is_none() {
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
        }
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
                &Zeroizing::new(reveal.to_bytes()),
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

/// The team's open join requests: none that is finished, refused or has ended.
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
        // The relay lists a finished one for the approver to read the proof.
        .filter(|join| join.done.is_none())
        .map(|join| OpenRequest {
            n: join.n,
            opened_ms: join.opened_ms,
            expires_ms: join.expires_ms,
            answered: join.challenged.is_some(),
        })
        .collect())
}

/// Refuses open request `n`, answered or not, so that one the owner will not add holds no place
/// among those open.
pub fn refuse_request(
    transport: &dyn Transport,
    access: &Access,
    keys: &Keys,
    n: u64,
) -> Result<(), JoinError> {
    relay(transport, access, keys.org, keys.org)
        .tell(&format!("join/{n}/refuse"), &JoinRefuse)
        .map_err(refused)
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
/// the reveal is checked against again, and the id of the computer being added, to take it back if
/// the request ends first. Only a team log request waits for a second owner, so it names no log.
/// No `Debug` or `Clone`: it holds a seed.
#[non_exhaustive]
pub struct Pending {
    pub request: u64,
    pub ephemeral: JoinSeed,
    pub commitment: [u8; 32],
    pub device: brain_seal::Id,
}

/// The version of a `Pending`'s bytes.
const PENDING: u8 = 1;

impl Pending {
    /// For the secret store: the version, the request number big endian, the seed, the
    /// commitment and the computer's id, 89 bytes.
    pub fn to_bytes(&self) -> Zeroizing<Vec<u8>> {
        let mut out = Zeroizing::new(Vec::with_capacity(1 + 8 + 32 + 32 + 16));
        out.push(PENDING);
        out.extend_from_slice(&self.request.to_be_bytes());
        out.extend_from_slice(&*self.ephemeral.to_bytes());
        out.extend_from_slice(&self.commitment);
        out.extend_from_slice(&self.device);
        out
    }

    /// Refuses a version it does not know, and any other length.
    pub fn from_bytes(bytes: &[u8]) -> Result<Pending, JoinError> {
        let bad = || JoinError::Refused("not a waiting approval of this version");
        let (&version, rest) = bytes.split_first().ok_or_else(bad)?;
        let (request, rest) = rest.split_first_chunk::<8>().ok_or_else(bad)?;
        let (seed, rest) = rest.split_first_chunk::<32>().ok_or_else(bad)?;
        let (commitment, rest) = rest.split_first_chunk::<32>().ok_or_else(bad)?;
        let device = rest.try_into().map_err(|_| bad())?;
        if version != PENDING {
            return Err(bad());
        }
        Ok(Pending {
            request: u64::from_be_bytes(*request),
            ephemeral: JoinSeed::from_bytes(seed),
            commitment: *commitment,
            device,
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
        let held = listed(transport, &access, keys.org, n).map_err(refused)?;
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

    /// Says whose computer this is, and returns the name the team knows them by, or will. The name
    /// of another person with a computer is `NameTaken`, so that the owner can say it is that
    /// person, by id, or give another name. `approve` without it is `Refused`.
    pub fn whose(
        &mut self,
        transport: &dyn Transport,
        state: &State,
        keys: &Keys,
        whose: Whose,
    ) -> Result<String, JoinError> {
        let team = self.request.team(transport, state, keys)?;
        let (_, name) = person(&team, &whose)?;
        self.whose = Some(whose);
        Ok(name)
    }

    /// Ends a challenged request the owner will not add, so that the joiner is told.
    pub fn decline(self, transport: &dyn Transport) -> Result<(), JoinError> {
        self.request.refuse(transport)
    }

    /// The name the joining computer gives itself, once `challenge` has had its reveal.
    pub fn computer(&self) -> Option<&str> {
        self.reveal
            .as_ref()
            .map(|reveal| reveal.device.computer.as_str())
    }

    /// Answers with the inviter's signed challenge and returns the finish code to show. Between
    /// reads of the request it waits on `waiter`, as `approve` and `resume` do: to stop any of
    /// them, refuse the request and wake it.
    pub fn challenge(
        &mut self,
        transport: &dyn Transport,
        waiter: &dyn Waiter,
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
            &Zeroizing::new(challenge.to_bytes()),
        )?;
        request.tell(transport, "challenge", &JoinChallenge { sealed })?;
        let held = request.wait(transport, waiter, ANSWER_WAIT, |held| held.reveal.is_some())?;
        let (reveal, codes) = request.revealed(transport, &held)?;
        self.reveal = Some(reveal);
        Ok(codes.finish)
    }

    /// Takes the approve code typed here, commits `AddDevice`, sends the welcome and shares that
    /// person's folders. It returns once the new computer has proved it typed the finish code.
    /// Where it does not, or anything else fails after the `AddDevice`, the computer is taken back
    /// out of the team, and where that fails too, or a commit had no answer and nothing is found to
    /// take back, the error is `MayRemain`. A computer the team turns out to have confirmed stays
    /// and is welcomed. Any error once the code matched refuses the request, unless the computer
    /// stays in the team.
    pub fn approve(
        self,
        transport: &dyn Transport,
        waiter: &dyn Waiter,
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
        let device = &reveal.device;
        let party = request.party(transport, state, keys);
        let added = request.add(&party, waiter, &whose, device, &codes.finish);
        // Nobody will be welcomed by this request now, and the joiner is told where it can be.
        if added.is_err() {
            let _ = request.refuse(transport);
        }
        let Some(welcome) = added? else {
            return Ok(Approved::Waiting(Pending {
                request: request.n,
                ephemeral: request.seed,
                commitment: request.asked.commitment,
                device: device.id,
            }));
        };
        request.grant(transport, state, keys, device)?;
        Ok(Approved::Welcome(welcome))
    }

    /// Sends the welcome once the `AddDevice` is approved, across a restart: the relay is reached
    /// with `access` and the welcome is signed with the identity `keys` hold. `Expired` and
    /// `Mismatch` end the approval, with the computer taken back. After any other error it can be
    /// resumed again, and where the computer was taken back that says `Expired`. So does one
    /// that is neither listed nor proposed, and its request is refused where the relay allows it.
    pub fn resume(
        transport: &dyn Transport,
        waiter: &dyn Waiter,
        state: &State,
        access: &Access,
        keys: &Keys,
        pending: Pending,
    ) -> Result<Welcome, JoinError> {
        let device = pending.device;
        match Approving::welcome(transport, waiter, state, access, keys, pending) {
            // Nobody can be welcomed by a request that ended or does not check.
            Err(error @ (JoinError::Expired | JoinError::Mismatch)) => {
                let theirs = |d: &Device| d.id == device;
                take_out(transport, state, access, keys, &theirs)?;
                Err(error)
            }
            done => done,
        }
    }

    fn welcome(
        transport: &dyn Transport,
        waiter: &dyn Waiter,
        state: &State,
        access: &Access,
        keys: &Keys,
        pending: Pending,
    ) -> Result<Welcome, JoinError> {
        let access = Access {
            key: access.key.clone(),
            ticket: access.ticket.clone(),
        };
        let held = listed(transport, &access, keys.org, pending.request).map_err(refused)?;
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
        let device = &reveal.device;
        let computer = team.computers().into_iter().find(|c| c.device == *device);
        let Some(computer) = computer else {
            // It is not listed, so all there can be to take back is a proposal that waits.
            if taking_back(&team, &|d| d == device).is_some() {
                return Err(JoinError::Refused("a second owner has not approved yet"));
            }
            // Withdrawn, lapsed or taken back before: nobody will be welcomed by this request.
            let _ = request.refuse(transport);
            return Err(JoinError::Expired);
        };
        // What an earlier try got done is not done again: the relay takes each step once.
        let welcome = if computer.confirmed {
            request.welcomed(state, keys, device)?
        } else {
            let welcome = match held.welcome {
                Some(_) => request
                    .confirm(transport, waiter, state, keys, device, &codes.finish)
                    .and_then(|()| request.welcomed(state, keys, device)),
                None => request.admit(transport, waiter, state, keys, device, &codes.finish),
            };
            let joined = |_| request.welcomed(state, keys, device);
            let finished = request.or_take_out(transport, state, keys, device, welcome, joined);
            // Taken back, so nobody will be welcomed by this request.
            finished.inspect_err(|error| {
                if !matches!(error, JoinError::MayRemain(_)) {
                    let _ = request.refuse(transport);
                }
            })?
        };
        request.grant(transport, state, keys, device)?;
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
            done => return done,
        }
    }
}

/// What `take_out` leaves.
enum TakenOut {
    /// The team has confirmed the computer: it stays.
    Stays,
    /// What was there of it is taken back.
    Gone,
    /// The team as read says nothing of it.
    Unseen,
}

/// What takes back the computer `theirs` picks while it has not finished joining, and whether that
/// commit rotates the team's key: every proposal that would add it, or else the computer while the
/// team lists it unconfirmed.
fn taking_back(team: &Team, theirs: &dyn Fn(&Device) -> bool) -> Option<(TeamOp, bool)> {
    let adds =
        |op: &Proposable| matches!(op, Proposable::AddDevice { device, .. } if theirs(device));
    let proposals: Vec<_> = team
        .pending()
        .into_iter()
        .filter(|p| p.ops.iter().any(adds))
        .map(|p| p.hash)
        .collect();
    if !proposals.is_empty() {
        return Some((TeamOp::Withdraw { proposals }, false));
    }
    let listed = team.computers().into_iter();
    let computer = listed
        .filter(|c| !c.confirmed)
        .find(|c| theirs(&c.device))?;
    let device = computer.device.id;
    let remove = Proposable::RemoveDevice { device };
    Some((TeamOp::Change(remove), true))
}

/// Takes back a computer that has not finished joining, the one `theirs` picks.
fn take_out(
    transport: &dyn Transport,
    state: &State,
    access: &Access,
    keys: &Keys,
    theirs: &dyn Fn(&Device) -> bool,
) -> Result<TakenOut, JoinError> {
    let party = Party {
        transport,
        state,
        access,
        keys,
    };
    let mut took = false;
    for _ in 0..TRIES {
        let team = read_team(&party).map_err(refused)?;
        let Some(wanted) = taking_back(&team, theirs) else {
            // Nothing is left to take back, so one still listed has been confirmed.
            let computers = team.computers();
            let stays = computers.iter().any(|c| theirs(&c.device));
            return Ok(match (stays, took) {
                (true, _) => TakenOut::Stays,
                (false, true) => TakenOut::Gone,
                (false, false) => TakenOut::Unseen,
            });
        };
        // The log is pulled again for the commit, and it goes only where the roster it is made on
        // still calls for the same: a computer confirmed since is not removed.
        let make = |roster: &Roster| match roster {
            Roster::Team(team) if taking_back(team, theirs).as_ref() == Some(&wanted) => {
                Ok(vec![Op::Team(wanted.0.clone())])
            }
            _ => Err(SyncError::Conflict),
        };
        match control(transport, state, access, keys, keys.org, wanted.1, &make) {
            Ok(()) => took = true,
            Err(SyncError::Conflict) => {}
            Err(error) => return Err(refused(error)),
        }
    }
    Err(refused(SyncError::Conflict))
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
    /// that does not answer, or asks for fewer reads, is asked again until then.
    fn wait(
        &self,
        transport: &dyn Transport,
        waiter: &dyn Waiter,
        limit: Duration,
        there: impl Fn(&JoinState) -> bool,
    ) -> Result<JoinState, JoinError> {
        let limit = u64::try_from(limit.as_millis()).unwrap_or(u64::MAX);
        let until = now_ms().saturating_add(limit);
        loop {
            let ended = match listed(transport, &self.access, self.org, self.n) {
                Ok(held) if there(&held) => return Ok(held),
                Ok(held) if now_ms() >= held.expires_ms.saturating_add(SKEW_MS) => {
                    return Err(JoinError::Expired);
                }
                Ok(_) => JoinError::Expired,
                Err(error @ (SyncError::Offline | SyncError::Refused(429))) => refused(error),
                Err(error) => return Err(refused(error)),
            };
            if now_ms() >= until {
                return Err(ended);
            }
            waiter.wait(Some(PAUSE));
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

    /// The team as its log now stands.
    fn team(
        &self,
        transport: &dyn Transport,
        state: &State,
        keys: &Keys,
    ) -> Result<Team, JoinError> {
        read_team(&self.party(transport, state, keys)).map_err(refused)
    }

    fn party<'a>(
        &'a self,
        transport: &'a dyn Transport,
        state: &'a State,
        keys: &'a Keys,
    ) -> Party<'a> {
        Party {
            transport,
            state,
            access: &self.access,
            keys,
        }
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

    /// Shares with `device` what its person's role and other computers give it.
    fn grant(
        &self,
        transport: &dyn Transport,
        state: &State,
        keys: &Keys,
        device: &Device,
    ) -> Result<(), JoinError> {
        grant_joined(&self.party(transport, state, keys), device.id).map_err(|_| {
            JoinError::Refused("the computer joined, but a folder could not be shared with it")
        })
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

    /// Adds the computer to the team and welcomes it, giving the welcome, or proposes it where a
    /// second owner must say yes, giving none.
    fn add(
        &self,
        p: &Party<'_>,
        waiter: &dyn Waiter,
        whose: &Whose,
        device: &Device,
        finish: &JoinCode,
    ) -> Result<Option<Welcome>, JoinError> {
        let Party {
            transport,
            state,
            keys,
            ..
        } = *p;
        let team = self.team(transport, state, keys)?;
        let (person, name) = person(&team, whose)?;
        let add = Proposable::AddDevice {
            person,
            name,
            device: device.clone(),
        };
        if team.owners() >= 2 {
            // Held first: a proposal for a request that has ended could not be welcomed.
            self.tell(transport, "hold", &JoinHold)?;
            let propose = TeamOp::Propose { ops: vec![add] };
            let proposed = self.commit(transport, state, keys, keys.org, false, &|_| {
                Ok(vec![Op::Team(propose.clone())])
            });
            self.or_take_out(transport, state, keys, device, proposed, Err)?;
            return Ok(None);
        }
        let welcome = self
            .commit(transport, state, keys, keys.org, false, &|_| {
                let change = Op::Team(TeamOp::Change(add.clone()));
                Ok(vec![change])
            })
            .and_then(|()| self.admit(transport, waiter, state, keys, device, finish));
        let joined = |_| self.welcomed(state, keys, device);
        self.or_take_out(transport, state, keys, device, welcome, joined)
            .map(Some)
    }

    /// Gives what `step`, made to finish `device`'s join, gave. Where it failed, takes the
    /// computer back. One the team turns out to have confirmed stays, and `stays` says what the
    /// step comes to then. The computer is named where it cannot be taken back, and where a step
    /// had no answer and the team as read shows nothing to take back.
    fn or_take_out<T>(
        &self,
        transport: &dyn Transport,
        state: &State,
        keys: &Keys,
        device: &Device,
        step: Result<T, JoinError>,
        stays: impl FnOnce(JoinError) -> Result<T, JoinError>,
    ) -> Result<T, JoinError> {
        step.or_else(|error| {
            let theirs = |d: &Device| d == device;
            let named = || JoinError::MayRemain(device.computer.clone());
            match take_out(transport, state, &self.access, keys, &theirs) {
                Ok(TakenOut::Stays) => stays(error),
                Ok(TakenOut::Unseen) if matches!(error, JoinError::Offline(_)) => Err(named()),
                Ok(TakenOut::Gone | TakenOut::Unseen) => Err(error),
                Err(_) => Err(named()),
            }
        })
    }

    /// Welcomes a computer the team now lists and waits for its proof.
    fn admit(
        &self,
        transport: &dyn Transport,
        waiter: &dyn Waiter,
        state: &State,
        keys: &Keys,
        device: &Device,
        finish: &JoinCode,
    ) -> Result<Welcome, JoinError> {
        let welcome = self.welcomed(state, keys, device)?;
        let signed = SignedWelcome::sign(welcome, &keys.seed.identity(keys.org.0));
        let sealed = seal(
            &device.wrap,
            WrapKind::Welcome,
            self.org,
            self.org,
            &Zeroizing::new(signed.to_bytes()),
        )?;
        // Where the relay holds a welcome, only the reply was lost, or a resume got there first.
        // The joiner may have it either way, so the join goes on.
        if let Err(error) = self.tell(transport, "welcome", &JoinWelcome { sealed }) {
            let held = self.wait(transport, waiter, DONE_WAIT, |_| true);
            if !held.is_ok_and(|held| held.welcome.is_some()) {
                return Err(error);
            }
        }
        self.confirm(transport, waiter, state, keys, device, finish)?;
        Ok(welcome)
    }

    /// Waits for the new computer's proof. A good one is answered by `Confirm`.
    fn confirm(
        &self,
        transport: &dyn Transport,
        waiter: &dyn Waiter,
        state: &State,
        keys: &Keys,
        device: &Device,
        finish: &JoinCode,
    ) -> Result<(), JoinError> {
        let proved = self
            .wait(transport, waiter, DONE_WAIT, |held| held.done.is_some())
            .and_then(|held| {
                let proof = held.done.ok_or(JoinError::Expired)?.proof;
                let proof =
                    IdentitySignature::from_bytes(&proof).map_err(|_| JoinError::Mismatch)?;
                let (org, number) = (self.org.0, self.number());
                verify_done(&device.identity, org, org, self.n, &number, finish, &proof)
                    .map_err(|_| JoinError::Mismatch)
            });
        proved?;
        let confirm = TeamOp::Confirm { device: device.id };
        self.commit(transport, state, keys, keys.org, false, &|_| {
            Ok(vec![Op::Team(confirm.clone())])
        })
    }
}

/// The longest an approver waits for a reveal, and for a proof, by its own clock: the relay ends
/// an unanswered request after 30 minutes and an answered one after 10.
const ANSWER_WAIT: Duration = Duration::from_secs(31 * 60);
const DONE_WAIT: Duration = Duration::from_secs(15 * 60);

/// How long an approver waits between two reads of a request.
const PAUSE: Duration = Duration::from_secs(1);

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
        most: MOST,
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
    plain: &Zeroizing<Vec<u8>>,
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
) -> Result<JoinState, SyncError> {
    let joins: Joins = relay(transport, access, org, org).get("join")?;
    let held = joins.open.into_iter().find(|join| join.n == n);
    // One that is not listed has ended.
    held.ok_or(SyncError::Refused(410))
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

/// The id and name `AddDevice` carries for `whose`. For a person the team holds, both are the
/// team's.
fn person(team: &Team, whose: &Whose) -> Result<([u8; 16], String), JoinError> {
    let (id, name) = match whose {
        Whose::Existing(id) => team
            .people()
            .into_iter()
            .find(|p| p.id == *id)
            .map(|p| (p.id, p.name))
            .ok_or(JoinError::Refused("the team holds no such person"))?,
        Whose::New(name) => {
            check_name(name).map_err(|_| JoinError::Refused("not a person's name"))?;
            (random_id(), name.clone())
        }
    };
    team.name_is_free(id, &name)
        .map_err(|_| JoinError::NameTaken)?;
    Ok((id, name))
}
