//! Making a team, sharing a folder with it, taking a folder a teammate shared, and the owner pass
//! that keeps every folder's members in step with the team log. Nothing here asks the person: the
//! caller has had its yes before it calls, and checks a folder's name and path itself.

use std::path::Path;

use brain_wire::Id;

use crate::keys::{Access, Keys};
use crate::log::SyncError;
use crate::state::State;
use crate::transport::Transport;

/// What a team call works on: the transport, `sync.db`, the access this computer presents and its
/// keys.
pub struct Party<'a> {
    pub transport: &'a dyn Transport,
    pub state: &'a State,
    pub access: &'a Access,
    pub keys: &'a Keys,
}

/// A team made on this computer and not yet sent: its seed, its recovery kit and its first entry.
/// Nothing leaves the computer until `commit`. No `Debug`: it holds the seed and the kit.
pub struct Founding {
    _todo: (),
}

/// Makes a team: a new seed, a recovery kit and the team log's first entry, all on this computer.
/// `computer` is this computer's name and `person` the creator's, both as the team will show them.
/// The organisation comes from the ticket, read but not verified, as only the relay can verify it.
pub fn found(
    relay: &str,
    ticket: &str,
    computer: &str,
    person: &str,
) -> Result<Founding, SyncError> {
    let _ = (relay, ticket, computer, person);
    todo!("Task 11 P2")
}

impl Founding {
    /// The recovery kit as the person copies it down. It is written nowhere.
    pub fn kit(&self) -> &str {
        todo!("Task 11 P2")
    }

    /// Sends the team log's first commit. The caller saves the keys and the ticket.
    pub fn commit(self, transport: &dyn Transport, state: &State) -> Result<Keys, SyncError> {
        let _ = (transport, state);
        todo!("Task 11 P2")
    }
}

/// Makes a folder log for the folder at `path`, named `name`, granting every computer of each of
/// `people` (person names as the team log holds them) besides the owners, in one commit, and maps
/// it to `path` here. Returns the new log.
pub fn share(p: &Party<'_>, path: &Path, name: &str, people: &[String]) -> Result<Id, SyncError> {
    let _ = (p, path, name, people);
    todo!("Task 11 P2")
}

/// The folder logs this computer is granted and has no folder for yet, each with its name.
pub fn offered(p: &Party<'_>) -> Result<Vec<(Id, String)>, SyncError> {
    let _ = p;
    todo!("Task 11 P2")
}

/// Takes a folder a teammate shared into `path` here.
pub fn accept(state: &State, log: Id, path: &Path) -> Result<(), SyncError> {
    let _ = (state, log, path);
    todo!("Task 11 P2")
}

/// Brings every folder log this owner computer can write in step with the team log: revokes a
/// computer the team removed, rotating that folder, grants a computer that is missing, and makes
/// each right match the person's role.
pub fn owner_pass(p: &Party<'_>) -> Result<(), SyncError> {
    let _ = p;
    todo!("Task 11 P2")
}
