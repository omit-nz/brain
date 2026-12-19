//! Joining: a new computer asks, an owner approves with two codes typed on the two computers.

use std::fmt;

use brain_seal::codes::JoinCode;
use brain_seal::join::Welcome;
use brain_seal::{DeviceSeed, JoinSeed};
use brain_wire::Id;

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

/// An owner approving a request.
pub struct Approving {
    _state: (),
}

/// What an approval needs again after a restart, and all the secret store keeps of it: the request
/// number, the join seed its reply key and number are made from, and the request's commitment, which
/// the reveal is checked against again. No `Debug` or `Clone`: it holds a seed.
#[non_exhaustive]
pub struct Pending {
    pub request: u64,
    pub ephemeral: JoinSeed,
    pub commitment: [u8; 32],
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
