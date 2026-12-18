//! The state of a folder log: who is listed, with what right, and the epoch. One `apply` per
//! entry, in log order.

use crate::roster::{Listing, Member, Team};
use crate::{Clear, Id, Position, Refused, SignedChanges, SignedOp};

/// What a folder log's first entry is judged against.
pub enum Anchor<'a> {
    /// The team log, whose owners' computers may make a folder. A signer it does not list yet
    /// holds the entry (`NotYet`).
    Team(&'a Team),
    /// A partner holds no team log and trusts the folder's first entry by its hash.
    Pinned([u8; 32]),
}

/// The folder log's state.
#[derive(Debug, Clone)]
pub struct Folder {
    _state: (),
}

impl Folder {
    /// The state after a log's first entry, which must be a `Create` at epoch 1.
    pub fn create(
        op: &SignedOp,
        position: &Position,
        clear: &Clear,
        hash: [u8; 32],
        anchor: &Anchor,
    ) -> Result<Folder, Refused> {
        let _ = (op, position, clear, hash, anchor);
        todo!("Task 3")
    }

    /// Takes the next entry in log order, or says why not and changes nothing. It takes no view of
    /// the team log, so every reader judges one folder log alike.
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

    /// The keys the relay should list on this log, as the state leaves them.
    pub fn access_list(&self) -> Vec<Listing> {
        todo!("Task 3")
    }

    pub fn epoch(&self) -> u32 {
        todo!("Task 3")
    }

    /// The id of the folder's log, which its `Create` entry sits in.
    pub fn log(&self) -> Id {
        todo!("Task 3")
    }

    /// The name the `Create` gave the folder.
    pub fn name(&self) -> &str {
        todo!("Task 3")
    }

    /// Every computer the log has listed, with the right it holds now.
    pub fn members(&self) -> Vec<Member> {
        todo!("Task 3")
    }

    /// Holds only if the computer that signed `changes` may write in this state. A batch of none
    /// or of more than 200 changes is refused whoever signed it.
    pub fn verify_changes(
        &self,
        changes: &SignedChanges,
        position: &Position,
        clear: &Clear,
    ) -> Result<(), Refused> {
        if !changes.changes.is_sized() {
            return Err(Refused::Rule("changes count"));
        }
        let _ = (position, clear);
        todo!("Task 3")
    }
}
