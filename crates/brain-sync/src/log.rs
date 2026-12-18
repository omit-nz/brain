//! A log as the client keeps it: pulled, verified and applied in order, and pushed in sealed
//! batches. Nothing here writes a folder; `folder` does.

use brain_seal::{ActorKind, Change};
use brain_wire::Id;

use crate::keys::{Access, Keys};
use crate::state::State;
use crate::transport::Transport;

/// What the folder says of one file, in plaintext. `push` seals each body under the log's current
/// epoch, uploads the blobs in batches on eight parallel requests, then commits entries of up to
/// 200 changes, as many entries in one commit as the 2097152 byte limit holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Local {
    pub file: Id,
    pub base: Option<u64>,
    pub path: String,
    /// None for a delete.
    pub body: Option<Vec<u8>>,
    pub moved: bool,
    pub actor: ActorKind,
}

/// One change taken from the log, in log order, with its file opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    pub seq: u64,
    pub device: Id,
    pub change: Change,
    pub body: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SyncError {
    /// A 409 or a new epoch: the caller pulls, applies, recomputes its changes and tries again, at
    /// most 5 times.
    #[error("the log moved on")]
    Conflict,
    #[error("the relay could not be reached")]
    Offline,
    /// This computer's clock is more than a minute off the relay's.
    #[error("this computer's clock is wrong")]
    ClockWrong,
    #[error("the ticket has expired")]
    TicketExpired,
    /// The relay changed a history already seen.
    #[error("the relay changed a history already seen")]
    Forked,
    /// The state the entries leave has no grant for this computer.
    #[error("this computer was removed")]
    Removed,
    #[error("the relay refused with {0}")]
    Refused(u16),
}

/// Everything after the applied cursor, which it does not move. It reads every page first and
/// applies the control entries, returns `Removed` with no blob fetched if they leave no grant for
/// this computer, and otherwise fetches a blob only for the last `Put` of each file.
pub fn pull(
    state: &State,
    transport: &dyn Transport,
    access: &Access,
    keys: &Keys,
    log: Id,
) -> Result<Vec<Applied>, SyncError> {
    let _ = (state, transport, access, keys, log);
    todo!("Task 7")
}

/// Seals and sends `changes`, returning the sequence of each entry made. `Conflict` on a 409 or a
/// new epoch, never resealing by itself.
pub fn push(
    state: &State,
    transport: &dyn Transport,
    access: &Access,
    log: Id,
    keys: &Keys,
    changes: &[Local],
) -> Result<Vec<u64>, SyncError> {
    let _ = (state, transport, access, log, keys, changes);
    todo!("Task 7")
}
