//! The entries of a log as the relay serves them, held against what was seen before.

use brain_wire::{Entry, Head, Id, Page};

use super::SyncError;
use super::relay::Relay;

/// Every entry after `after`, page by page.
pub(super) fn entries(relay: &Relay<'_>, after: u64) -> Result<Vec<Entry>, SyncError> {
    let mut all: Vec<Entry> = Vec::new();
    loop {
        let last = all.last().map_or(after, |entry| entry.seq);
        let page: Page = relay.get(&format!("entries?after={last}"))?;
        // A page that claims more and brings nothing new would be asked for without end.
        let stuck = page.entries.last().is_none_or(|entry| entry.seq <= last);
        all.extend(page.entries);
        if !page.more {
            return Ok(all);
        }
        if stuck {
            return Err(SyncError::Forked);
        }
    }
}

/// Holds only if `entries` are one unbroken run of this log from `after`, and reach the highest
/// head seen with the same hash there. Returns the head they end at, none for an empty log.
///
/// The first entry's back hash is not checked when `after` is past the start: the entry at the high
/// water is read again, and its hash commits to every entry before it.
pub(super) fn chain(
    entries: &[Entry],
    org: Id,
    log: Id,
    after: u64,
    high: Option<Head>,
) -> Result<Option<Head>, SyncError> {
    let mut head: Option<Head> = (after == 0).then(Head::default);
    for (seq, entry) in (after + 1..).zip(entries) {
        if entry.org != org || entry.log != log || entry.seq != seq {
            return Err(SyncError::Forked);
        }
        match &mut head {
            Some(head) => head.extend(entry).map_err(|_| SyncError::Forked)?,
            None => {
                head = Some(Head {
                    seq,
                    hash: entry.hash(),
                });
            }
        }
        if high.is_some_and(|high| high.seq == seq && high.hash != entry.hash()) {
            return Err(SyncError::Forked);
        }
    }
    let head = head.filter(|head| head.seq > 0);
    if high.is_some_and(|high| head.is_none_or(|head| head.seq < high.seq)) {
        return Err(SyncError::Forked);
    }
    Ok(head)
}
