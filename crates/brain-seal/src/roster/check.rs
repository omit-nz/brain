//! What every control entry is held to, in a team log and in a folder log alike: its place in the
//! log, its epoch, and the shape of its clear part.

use crate::roster::{FolderOp, Op, TeamOp};
use crate::{Clear, Id, Position, Refused, SignedOp};

pub(super) fn rule<T>(name: &'static str) -> Result<T, Refused> {
    Err(Refused::Rule(name))
}

/// The last entry a state took.
#[derive(Debug, Clone, Copy)]
pub(super) struct Last {
    pub seq: u64,
    pub hash: [u8; 32],
}

impl Last {
    /// Holds if `position` is later in this log. An entry a reader skipped leaves a gap, so the
    /// hash is compared only for the very next one.
    pub fn precedes(&self, position: &Position, org: Id, log: Id) -> Result<(), Refused> {
        let next = self.seq.checked_add(1) == Some(position.seq);
        if (position.org, position.log) != (org, log)
            || position.seq <= self.seq
            || next && position.prev != self.hash
        {
            return rule("position");
        }
        Ok(())
    }
}

/// An entry's epoch is the log's, or for a `NewEpoch` the higher one it starts. A `NewEpoch`, and
/// no other entry, has a back link, and it links the epoch before it.
pub(super) fn epoch(
    current: u32,
    starts: Option<u32>,
    position: &Position,
    clear: &Clear,
) -> Result<(), Refused> {
    let right = match starts {
        Some(new) => new > current && position.epoch == new,
        None => position.epoch == current,
    };
    if !right {
        return rule("epoch");
    }
    // The link's layout: suite byte 1, then the epoch of the key it holds.
    let from = clear.back.as_ref().map(|back| back.get(..5));
    let expected = [&[1][..], &current.to_be_bytes()].concat();
    let linked = match (starts, from) {
        (Some(_), Some(from)) => from == Some(&expected[..]),
        (None, None) => true,
        _ => false,
    };
    if !linked {
        return rule("back link");
    }
    Ok(())
}

/// The shape of an approval and of a voiding `NewEpoch` is here before the rules that judge them, so
/// an entry with either is refused.
pub(super) fn unapproved(op: &SignedOp) -> Result<(), Refused> {
    if !op.approvals.is_empty() {
        return rule("approver");
    }
    match &op.op {
        Op::Team(TeamOp::NewEpoch { void_from, .. })
        | Op::Folder(FolderOp::NewEpoch { void_from, .. })
            if void_from.is_some() =>
        {
            rule("void")
        }
        _ => Ok(()),
    }
}

/// One wrap for each new recipient.
pub(super) fn wraps(clear: &Clear, recipients: usize) -> Result<(), Refused> {
    if clear.wraps.len() != recipients {
        return rule("wraps");
    }
    Ok(())
}
