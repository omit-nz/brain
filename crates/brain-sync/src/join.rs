//! Joining: a new computer asks, an owner approves with two codes typed on the two computers.

use brain_seal::DeviceSeed;
use brain_seal::join::Welcome;
use brain_wire::Id;

use crate::keys::Access;
use crate::state::State;
use crate::transport::{Offline, Transport};

/// What an invite says, as one pasted string. `log` names a partner's folder; `inviter` is the
/// SHA-256 of the inviter's `IdentityPublic`, which the challenge carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invite {
    pub relay: String,
    pub org: Id,
    pub log: Option<Id>,
    pub ticket: String,
    pub inviter: [u8; 32],
    pub genesis: [u8; 32],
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

/// Where a joining computer's request stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Polled {
    Waiting,
    /// The approver has answered: the code to show, which the approver types.
    Challenged {
        approve_code: String,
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

/// What an approval needs again after a restart: the request number and the ephemeral seed, which
/// is all the secret store keeps of it.
#[non_exhaustive]
pub struct Pending {
    pub request: u64,
}

/// Where an approval ends: the welcome sent, or, where a second owner must say yes, a request held
/// for 24 hours.
pub enum Approved {
    Welcome(Welcome),
    Waiting(Pending),
}

impl Approving {
    /// Opens request `n`, which the joiner made.
    pub fn open(
        transport: &dyn Transport,
        access: &Access,
        n: u64,
    ) -> Result<Approving, JoinError> {
        let _ = (transport, access, n);
        todo!("Task 10")
    }

    /// Answers with the inviter's signed challenge and returns the finish code to show.
    pub fn challenge(&mut self, transport: &dyn Transport) -> Result<String, JoinError> {
        let _ = transport;
        todo!("Task 10")
    }

    /// Takes the approve code typed here, commits `AddDevice` and a grant in each folder of that
    /// person, and sends the welcome.
    pub fn approve(
        self,
        transport: &dyn Transport,
        state: &State,
        code: &str,
    ) -> Result<Approved, JoinError> {
        let _ = (transport, state, code);
        todo!("Task 10")
    }

    /// Sends the welcome once the `AddDevice` is approved, across a restart.
    pub fn resume(
        transport: &dyn Transport,
        state: &State,
        pending: Pending,
    ) -> Result<Welcome, JoinError> {
        let _ = (transport, state, pending);
        todo!("Task 10")
    }
}
