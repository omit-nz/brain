//! Removing a computer from the team, or a person from one folder: each a commit that revokes,
//! rotates the key and cuts the access list, safe to repeat from where it was cut short.

use anyhow::Result;
use brain_seal::{Folder, Team};
use brain_wire::Id;

use crate::keys::{Access, Keys};
use crate::state::State;
use crate::transport::Transport;

/// What a removal has done: the logs that answered, and the logs still waiting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removal {
    pub done: Vec<Id>,
    pub waiting: Vec<Id>,
}

/// What the auditor finds wrong in the team log and the folder logs together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Finding {
    /// A folder still lists a computer the team has removed. `folder` is `Folder::log` of it.
    FolderListsRemoved { folder: Id, device: Id },
    /// A folder lacks a grant for a computer that should hold it.
    MissingGrant { folder: Id, device: Id },
    /// A `Revoke` with no `NewEpoch` after it: writes stop until the next `NewEpoch`.
    RevokeWithoutNewEpoch { folder: Id },
}

/// Removes `device` from the whole team: the team log first, then every folder it was in.
pub fn remove_device(
    state: &State,
    transport: &dyn Transport,
    access: &Access,
    keys: &Keys,
    device: Id,
) -> Result<Removal> {
    let _ = (state, transport, access, keys, device);
    todo!("Task 14")
}

/// Removes every computer of `person` from `folder`, in one commit. Refused for an owner.
pub fn remove_from_folder(
    state: &State,
    transport: &dyn Transport,
    access: &Access,
    keys: &Keys,
    person: Id,
    folder: Id,
) -> Result<Removal> {
    let _ = (state, transport, access, keys, person, folder);
    todo!("Task 14")
}

pub fn audit(team: &Team, folders: &[Folder]) -> Vec<Finding> {
    let _ = (team, folders);
    todo!("Task 14")
}
