//! The state of a team log: who is in the team, which computers they have, who may do what, and
//! what waits for a second owner's yes. One `apply` per entry, in log order.

use crate::roster::{Device, Held, Proposable, Role};
use crate::{Clear, Id, Position, Refused, SignedOp};

/// The most computers a team holds, removed ones not counted. `AddDevice` refuses the next one.
/// It caps the computers of a team and nothing else: a folder `FolderOp::Create` carries every
/// `Member` whole (3274 bytes each, see the control tests) against the relay's `MOST_ENTRY_BYTES`
/// of 524288, so a folder has its own size bound, which Task 3 enforces.
pub const MOST_DEVICES: usize = 200;

/// A key the relay lists for a log, with what it may do there and until when (the relay's clock).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Listing {
    pub key: [u8; 32],
    pub right: Held,
    pub not_after: Option<u64>,
}

/// A person in the team.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    pub id: Id,
    pub name: String,
    pub role: Role,
}

/// A computer in the team now. It is unconfirmed until a confirmed owner computer other than itself
/// confirms it, and an unconfirmed computer approves nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Computer {
    pub person: Id,
    pub device: Device,
    pub confirmed: bool,
}

/// A computer the team removed. `until_seq` is the entry that removed it, the last one it reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removed {
    pub person: Id,
    pub device: Id,
    pub access: [u8; 32],
    pub until_seq: u64,
}

/// A `Propose` entry that no `Approve`, `Withdraw` or failing operation has ended yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposal {
    pub hash: [u8; 32],
    pub by: Id,
    pub ops: Vec<Proposable>,
}

/// The team log's state.
#[derive(Debug, Clone)]
pub struct Team {
    _state: (),
}

impl Team {
    /// The state after a log's first entry, which must be a `Genesis` at epoch 1.
    pub fn from_genesis(
        op: &SignedOp,
        position: &Position,
        clear: &Clear,
        hash: [u8; 32],
    ) -> Result<Team, Refused> {
        let _ = (op, position, clear, hash);
        todo!("Task 3")
    }

    /// Takes the next entry in log order, or says why not and changes nothing.
    pub fn apply(
        &mut self,
        op: &SignedOp,
        position: &Position,
        clear: &Clear,
        hash: [u8; 32],
    ) -> Result<(), Refused> {
        let _ = (op, position, clear, hash);
        todo!("Task 3")
    }

    /// The keys the relay should list on the team log, as the state leaves them.
    pub fn access_list(&self) -> Vec<Listing> {
        todo!("Task 3")
    }

    pub fn epoch(&self) -> u32 {
        todo!("Task 3")
    }

    /// The organisation, which is also the id of the team log.
    pub fn org(&self) -> Id {
        todo!("Task 3")
    }

    /// Every person, with the role they hold now.
    pub fn people(&self) -> Vec<Person> {
        todo!("Task 3")
    }

    /// Every computer not removed.
    pub fn computers(&self) -> Vec<Computer> {
        todo!("Task 3")
    }

    pub fn removed(&self) -> Vec<Removed> {
        todo!("Task 3")
    }

    /// The recovery kit's computer.
    pub fn kit(&self) -> &Device {
        todo!("Task 3")
    }

    pub fn pending(&self) -> Vec<Proposal> {
        todo!("Task 3")
    }
}
