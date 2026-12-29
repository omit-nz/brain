//! A log as the client keeps it: pulled, verified and applied in order, and pushed in sealed
//! batches. Nothing here writes a folder; `folder` does.

mod pull;
mod push;
mod read;
mod recipients;
mod relay;
mod replay;

pub(crate) use push::listed;
pub(crate) use recipients::{is_known, is_listed, recipients};
pub use relay::{MOST, Most};
pub(crate) use relay::{Relay, now_ms};
pub(crate) use replay::{ListedBy, Replay, Roster, position};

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
/// held. `cursor` is the sequence of the last entry taken, whatever it held, so a pass that read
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
    /// The log goes on past `cursor` and this pull stopped at a bound: the caller applies it and
    /// pulls again at once.
    pub more: bool,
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
    /// A 409, a new epoch, or a key a removed computer may hold: the caller pulls, applies,
    /// recomputes its changes and tries again, at most 5 times.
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
    /// The state the entries leave has no grant for this computer. On the first pull of a log it
    /// is no proof of an owner's act: the relay chooses what it serves.
    #[error("this computer was removed")]
    Removed,
    #[error("the relay refused with {0}")]
    Refused(u16),
    /// `sync.db` could not be read or written, with what it said. Nothing to do with the relay.
    #[error("the sync state could not be read or written: {0}")]
    Store(String),
}

/// What follows the applied cursor, up to `Most` at once, which it does not move: `folder::apply`
/// hands `Pulled::cursor` to `State::written`. Before it returns it raises the high water to the
/// last entry read that a computer the log lists signed, because `State::written` refuses a cursor
/// above the high water. An end that none signed is not kept, so a relay that made it up leaves
/// nothing here. It reads the log's control entries to its end first, returns `Removed` with no
/// blob fetched if they leave no grant for this computer, and otherwise fetches a blob only for the
/// last `Put` of each file. A batch that stopped at a bound is applied only once the log has been
/// read on from it to the high water, so such a pull reads the rest of the log once more and keeps
/// none of it. A probe is left out unsaid, since no computer sends one. It stops before a change by
/// a computer the team let go and the folder has not revoked yet.
pub fn pull(
    state: &State,
    transport: &dyn Transport,
    access: &Access,
    log: Id,
    keys: &Keys,
) -> Result<Pulled, SyncError> {
    pull_within(state, transport, access, log, keys, MOST)
}

/// `pull` held to `most`, which a test makes small, as `push_within` is `push`.
pub(crate) fn pull_within(
    state: &State,
    transport: &dyn Transport,
    access: &Access,
    log: Id,
    keys: &Keys,
    most: Most,
) -> Result<Pulled, SyncError> {
    let relay = Relay {
        transport,
        access,
        org: keys.org,
        log,
        most,
    };
    counted(state, log, || pull::pull(state, &relay, keys))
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
        most: MOST,
    };
    counted(state, log, || pull::control(state, &relay, keys))
}

/// What a push made, and which of the changes passed to it were left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pushed {
    /// The sequence of each entry made.
    pub seqs: Vec<u64>,
    /// The file of each change left out because the relay answered 413 to it on its own, at the
    /// upload of its blob or at its commit.
    pub left_out: Vec<Id>,
    /// The file of each put left out because its text might no longer go when its commit was made.
    pub held_back: Vec<Id>,
}

/// Seals and sends `changes`. `Conflict` on a 409 or a new epoch, never resealing by itself. A
/// change the relay answers 413 to on its own is named in `Pushed::left_out` and the rest are
/// committed, so that 413 is not `Refused(413)`. It is `Conflict` too while a computer removed from
/// the folder, or let go by the team, may hold the folder's key. The team log is read for that
/// before anything is sealed, so only a removal that lands between that read and the commit is
/// missed. A partner reads no team log, so for one only the folder's own removals count.
///
/// `may_go` says whether the text of a change may still go. It is asked right before the commit
/// that would carry the change, and may be asked more than once. A put it says no to is named in
/// `Pushed::held_back` and the rest are committed. A move it says no to is `Conflict`, with nothing
/// of that commit sent. A delete is not asked.
pub fn push(
    state: &State,
    transport: &dyn Transport,
    access: &Access,
    log: Id,
    keys: &Keys,
    changes: &[Local],
    may_go: &dyn Fn(Id) -> bool,
) -> Result<Pushed, SyncError> {
    push_within(state, transport, access, log, keys, changes, may_go, MOST)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn push_within(
    state: &State,
    transport: &dyn Transport,
    access: &Access,
    log: Id,
    keys: &Keys,
    changes: &[Local],
    may_go: &dyn Fn(Id) -> bool,
    most: Most,
) -> Result<Pushed, SyncError> {
    let relay = Relay {
        transport,
        access,
        org: keys.org,
        log,
        most,
    };
    counted(state, log, || {
        push::push(state, &relay, keys, changes, may_go)
    })
}

/// The bound on how often something is done again because a log moved on under it.
pub(crate) const TRIES: u32 = 5;

/// Says what the control operations of a commit are, given the state the first is made on.
pub(crate) type Make<'a> = dyn Fn(&Roster) -> Result<Vec<Op>, SyncError> + 'a;

/// The team log as held, once read.
pub(crate) fn team(state: &State, keys: &Keys) -> Result<Option<Team>, SyncError> {
    pull::team(state, keys)
}

/// Control operations on `log`, with the access list they leave, in one commit; see
/// `push::control`. The log is pulled first by the caller.
pub(crate) fn commit_control(
    state: &State,
    transport: &dyn Transport,
    access: &Access,
    log: Id,
    keys: &Keys,
    rotate: bool,
    make: &Make<'_>,
) -> Result<(), SyncError> {
    let relay = Relay {
        transport,
        access,
        org: keys.org,
        log,
        most: MOST,
    };
    counted(state, log, || {
        push::control(state, &relay, keys, rotate, make)
    })
}

/// `sync.db` could not be read or written: said as that, with every cause.
fn store(error: anyhow::Error) -> SyncError {
    SyncError::Store(format!("{error:#}"))
}

/// Runs a pass unless the log has stopped, and counts how the relay refused it: the same refusal
/// five times in a row stops the log, which then sends nothing until its person resets its folder.
/// So a log with no folder here, the team's among them, is never stopped. Nor is one that still
/// answers a pull, which starts the count again, so a refused push alone stops no reading. A 429,
/// which the caller retries, and a 404, which a blob not served yet answers, are not counted.
fn counted<T>(
    state: &State,
    log: Id,
    pass: impl FnOnce() -> Result<T, SyncError>,
) -> Result<T, SyncError> {
    if state.folder(log).map_err(store)?.is_none() {
        return pass();
    }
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
