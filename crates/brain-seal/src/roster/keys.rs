//! The keys a log's entries give a computer, read from the log in order.

use crate::roster::Anchor;
use crate::{DeviceSeed, EpochKey, Id, Payload, Position, Refused};

/// An entry as it reaches this crate, which has no entry type: its place, its hash, the header
/// bytes its payload is sealed against, and the payload.
#[derive(Debug, Clone, Copy)]
pub struct Logged<'a> {
    pub position: Position,
    pub hash: [u8; 32],
    pub header: &'a [u8],
    pub payload: &'a Payload,
}

/// Every epoch key `seed`'s computer can read from `entries`, which are a whole log in order.
/// First every clear wrap and back link gives a candidate, then the log is verified forward: a
/// candidate counts only once it opens its entry's `SignedOp` and the operation verifies and is
/// authorised. A team log's anchor is `Pinned` on its genesis hash. A folder log's first entry
/// signed by a computer the `Team` anchor does not list yet is `Refused::NotYet`, so the caller
/// pulls the team log again and reads this log once more.
pub fn log_keys(
    entries: &[Logged],
    seed: &DeviceSeed,
    org: Id,
    anchor: &Anchor,
) -> Result<Vec<(u32, EpochKey)>, Refused> {
    let _ = (entries, seed, org, anchor);
    todo!("Task 3")
}
