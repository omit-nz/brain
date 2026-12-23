//! A log as the client keeps it: pulled, verified and applied in order, and pushed in sealed
//! batches. Nothing here writes a folder; `folder` does.

mod held;
mod pull;
mod push;
mod read;
mod recipients;
mod relay;
mod replay;

pub(crate) use held::held;
pub(crate) use recipients::{let_go, recipients};
pub(crate) use relay::{Relay, now_ms};
pub(crate) use replay::Roster;

use brain_seal::{ActorKind, Change, Op, Team};
use brain_wire::Id;

use crate::keys::{Access, Keys};
use crate::state::State;
use crate::transport::Transport;

/// What the folder says of one file, in plaintext. `push` seals each body under the log's current
/// epoch, uploads the blobs in batches on twenty parallel requests, then commits entries of up to
/// `brain_seal::MOST_CHANGES` changes, as many entries in one commit as `brain_wire::MOST_BLOB_BYTES`
/// holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Local {
    pub file: Id,
    pub base: Option<u64>,
    pub path: String,
    /// None for a delete, and for a move, which `moved` tells apart.
    pub body: Option<Vec<u8>>,
    pub moved: bool,
    pub actor: ActorKind,
}

/// One change taken from the log, in log order, with its file opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    pub seq: u64,
    pub device: Id,
    /// The clock of the computer that wrote it, from its payload. It orders nothing.
    pub at_ms: u64,
    pub change: Change,
    pub body: Option<Vec<u8>>,
}

/// What a pull read: the changes to apply, how far it read, what it left out and whether the log is
/// held. `cursor` is the sequence of the last entry read, whatever it held, so a pass that read
/// only control entries or skipped ones still moves the applied cursor. A held pull is the one
/// exception: it applies nothing, and its `cursor` is the applied cursor the pull began at, so
/// `apply` leaves it where it was and the next pull reads the log again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pulled {
    pub applied: Vec<Applied>,
    pub cursor: u64,
    pub skipped: Vec<Skipped>,
    /// A folder's `Create` by a signer this computer does not know yet: nothing of the log is
    /// applied until the team log has been pulled again. `applied` is empty and `cursor` has not
    /// moved, or `apply` would step past a log it never applied.
    pub held: bool,
}

/// An entry, or one change of it, that a pull left out, named for status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Skipped {
    pub seq: u64,
    /// The file of the one change that did not open; none when the whole entry was left out.
    pub file: Option<Id>,
    pub why: SkipReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    BadSignature,
    /// The log's state at that entry does not let its author do it.
    AuthorRefused,
    UnknownSigner,
    /// A change whose body does not open under the log's keys.
    DoesNotOpen,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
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
    /// The team moved to rules this version does not know, so nothing of it is judged any more.
    #[error("the team follows newer rules: update brain")]
    Outdated,
    /// The state the entries leave has no grant for this computer.
    #[error("this computer was removed")]
    Removed,
    #[error("the relay refused with {0}")]
    Refused(u16),
    /// `sync.db` could not be read or written, with what it said. Nothing to do with the relay.
    #[error("the sync state could not be read or written: {0}")]
    Store(String),
}

/// Everything after the applied cursor, which it does not move: `folder::apply` hands
/// `Pulled::cursor` to `State::written`. Before it returns it raises the high water to the head it
/// read, because `State::written` refuses a cursor above the high water. It reads every page first
/// and applies the control entries, returns `Removed` with no blob fetched if they leave no grant
/// for this computer, and otherwise fetches a blob only for the last `Put` of each file.
pub fn pull(
    state: &State,
    transport: &dyn Transport,
    access: &Access,
    log: Id,
    keys: &Keys,
) -> Result<Pulled, SyncError> {
    let relay = Relay {
        transport,
        access,
        org: keys.org,
        log,
    };
    counted(state, log, || pull::pull(state, &relay, keys, true))
}

/// Takes `log`'s new control entries and fetches no file, as a pass over its members needs. True
/// where the log is held back until the team log has been read further.
pub(crate) fn pull_control(
    state: &State,
    transport: &dyn Transport,
    access: &Access,
    log: Id,
    keys: &Keys,
) -> Result<bool, SyncError> {
    let relay = Relay {
        transport,
        access,
        org: keys.org,
        log,
    };
    counted(state, log, || pull::pull(state, &relay, keys, false)).map(|pulled| pulled.held)
}

/// What a push made, and which of the changes passed to it the relay would not take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pushed {
    /// The sequence of each entry made.
    pub seqs: Vec<u64>,
    /// The file of each change left out because the relay answered 413 to it on its own, at the
    /// upload of its blob or at its commit.
    pub left_out: Vec<Id>,
}

/// Seals and sends `changes`. `Conflict` on a 409 or a new epoch, never resealing by itself. A
/// change the relay answers 413 to on its own is named in `Pushed::left_out` and the rest are
/// committed, so that 413 is not `Refused(413)`.
pub fn push(
    state: &State,
    transport: &dyn Transport,
    access: &Access,
    log: Id,
    keys: &Keys,
    changes: &[Local],
) -> Result<Pushed, SyncError> {
    let relay = Relay {
        transport,
        access,
        org: keys.org,
        log,
    };
    counted(state, log, || push::push(state, &relay, keys, changes))
}

/// Says what the control operations of a commit are, given the state the first is made on.
pub(crate) type Make<'a> = dyn Fn(&Roster) -> Result<Vec<Op>, SyncError> + 'a;

/// The team log as held, once read.
pub(crate) fn team(state: &State, keys: &Keys) -> Result<Option<Team>, SyncError> {
    pull::team(state, keys)
}

/// Control operations on `log`, with the access list they leave, in one commit; see
/// `push::control`. The log is pulled first by the caller. `kits` are the recovery kits typed, of
/// which the one the log lists approves what needs it.
pub(crate) fn commit_control(
    state: &State,
    transport: &dyn Transport,
    access: &Access,
    log: Id,
    keys: &Keys,
    kits: &[&Keys],
    make: &Make<'_>,
) -> Result<(), SyncError> {
    let relay = Relay {
        transport,
        access,
        org: keys.org,
        log,
    };
    counted(state, log, || {
        push::control(state, &relay, keys, kits, make)
    })
}

/// Where `log` leaves behind whoever holds `keys`: the first rotation they cannot follow that no
/// later one makes up for. The whole log is read for it.
pub(crate) fn lost(
    state: &State,
    relay: &Relay<'_>,
    keys: &Keys,
) -> Result<Option<u64>, SyncError> {
    Ok(pull::scan(state, relay, keys, u64::MAX)?.lost)
}

/// The kit begins an epoch of `relay.log`, for whoever the log lists, or with `void_from` for
/// whoever it listed before that entry, taking back every control entry from there on. The kit's
/// holder commits it under `relay.access`.
pub(crate) fn rotate(
    state: &State,
    relay: &Relay<'_>,
    kit: &Keys,
    void_from: Option<u64>,
) -> Result<(), SyncError> {
    push::rotate(state, relay, kit, void_from)
}

/// Posts a removed computer's sealed receipt to `log`. Not counted as a pass: a removed key has
/// nothing else to send there.
pub(crate) fn post_receipt(
    transport: &dyn Transport,
    access: &Access,
    org: Id,
    log: Id,
    receipt: &brain_wire::ReceiptBody,
) -> Result<(), SyncError> {
    Relay {
        transport,
        access,
        org,
        log,
    }
    .tell("removed", receipt)
}

/// `sync.db` could not be read or written: said as that, with every cause.
fn store(error: anyhow::Error) -> SyncError {
    SyncError::Store(format!("{error:#}"))
}

/// Runs a pass unless the log has stopped, and counts how the relay refused it: the same refusal
/// five times in a row stops the log, which then sends nothing until it is restarted. A 429, which
/// the caller retries, and a 404, which a blob not served yet answers, are not counted.
fn counted<T>(
    state: &State,
    log: Id,
    pass: impl FnOnce() -> Result<T, SyncError>,
) -> Result<T, SyncError> {
    if let Some(status) = state.stopped_status(log).map_err(store)? {
        return Err(SyncError::Refused(status));
    }
    let done = pass();
    match &done {
        Ok(_) => state.clear_refusals(log).map_err(store)?,
        Err(SyncError::Refused(status)) if !matches!(status, 404 | 429) => {
            state.record_refusal(log, *status).map_err(store)?;
        }
        Err(_) => {}
    }
    done
}
