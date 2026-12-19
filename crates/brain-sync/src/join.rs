//! Joining: a new computer asks, an owner approves with two codes typed on the two computers.

use std::fmt;

use brain_seal::codes::JoinCode;
use brain_seal::join::Welcome;
use brain_seal::{DeviceSeed, JoinSeed};
use brain_wire::Id;
use zeroize::Zeroizing;

use crate::keys::{Access, Keys};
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
    _state: (),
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
        let _ = (transport, invite, seed, name);
        todo!("Task 10")
    }

    pub fn poll(&mut self, transport: &dyn Transport) -> Result<Polled, JoinError> {
        let _ = transport;
        todo!("Task 10")
    }

    /// Takes the finish code the approver shows and reads the welcome. Nothing is pulled before.
    pub fn finish(
        self,
        transport: &dyn Transport,
        state: &State,
        code: &str,
    ) -> Result<Welcome, JoinError> {
        let _ = (transport, state, code);
        todo!("Task 10")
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
