//! What every control entry is held to, in a team log and in a folder log alike: its place in the
//! log, its epoch, and the shape of its clear part.

use crate::{Clear, Id, Position, Refused, WrapPublic};

pub(super) fn rule<T>(name: &'static str) -> Result<T, Refused> {
    Err(Refused::Rule(name))
}

/// Refuses a wrap key nothing can be sealed to: while one is listed no `NewEpoch` can be made.
pub(super) fn wrap_key(key: &WrapPublic) -> Result<(), Refused> {
    match crate::seal::recipient(key) {
        Ok(_) => Ok(()),
        Err(_) => rule("wrap key"),
    }
}

/// The highest epoch a `NewEpoch` may start from any lower one, which leaves as many again.
pub const MOST_EPOCH: u32 = u32::MAX / 2;

/// How far past the log's an epoch above `MOST_EPOCH` may still be, so a log brought to the bound
/// at once can go on rotating.
pub const MOST_EPOCHS_AHEAD: u32 = 64;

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

/// An entry's epoch is the log's, or for a `NewEpoch` the higher one it starts, which may not use
/// up the numbers later rotations need. A `NewEpoch`, and no other entry, has a back link, and it
/// links the epoch before it.
pub(super) fn epoch(
    current: u32,
    starts: Option<u32>,
    position: &Position,
    clear: &Clear,
) -> Result<(), Refused> {
    let right = match starts {
        Some(new) => {
            let ahead = new.checked_sub(current).is_some_and(|by| by > 0);
            let room = new <= MOST_EPOCH || new.saturating_sub(current) <= MOST_EPOCHS_AHEAD;
            ahead && room && position.epoch == new
        }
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

/// One wrap for each new recipient.
pub(super) fn wraps(clear: &Clear, recipients: usize) -> Result<(), Refused> {
    if clear.wraps.len() != recipients {
        return rule("wraps");
    }
    Ok(())
}
