//! The entries of a log as the relay serves them, held against what was seen before. Each page is
//! judged as it arrives, so a relay cannot make this computer gather what does not chain.

use brain_wire::{Entry, Head, Id, Page};

use super::SyncError;
use super::relay::Relay;

/// The most one pull gathers. The relay is not trusted to say a log has ended.
const MOST_ENTRIES: usize = 100_000;
const MOST_BYTES: usize = 256 * 1024 * 1024;

/// The run of entries taken so far.
struct Chain {
    org: Id,
    log: Id,
    high: Option<Head>,
    /// The sequence the next entry has.
    next: u64,
    /// The head of what was taken; unknown until the first entry when the run starts past one.
    head: Option<Head>,
    entries: Vec<Entry>,
    bytes: usize,
    most: (usize, usize),
}

impl Chain {
    fn new(org: Id, log: Id, after: u64, high: Option<Head>) -> Chain {
        Chain {
            org,
            log,
            high,
            next: after + 1,
            head: (after == 0).then(Head::default),
            entries: Vec::new(),
            bytes: 0,
            most: (MOST_ENTRIES, MOST_BYTES),
        }
    }

    /// What a run that does not hold at `seq` is: history changed where it touches what was seen,
    /// and otherwise a reply that is not a log.
    fn broken(&self, seq: u64) -> SyncError {
        match self.high {
            Some(high) if seq <= high.seq.saturating_add(1) => SyncError::Forked,
            _ => SyncError::Refused(400),
        }
    }

    /// Takes the next entry. The first one's back hash is not checked when the run starts past
    /// one: the entry at the high water is read again, and its hash commits to every entry before.
    fn take(&mut self, entry: Entry) -> Result<(), SyncError> {
        let seq = self.next;
        if entry.org != self.org || entry.log != self.log || entry.seq != seq {
            return Err(self.broken(seq));
        }
        let head = Head {
            seq,
            hash: entry.hash(),
        };
        let follows = self
            .head
            .is_none_or(|mut before| before.extend(&entry).is_ok());
        let changed = self
            .high
            .is_some_and(|high| high.seq == seq && high.hash != head.hash);
        if !follows || changed {
            return Err(self.broken(seq));
        }
        self.bytes += entry.payload.len() + 32 * entry.blobs.len();
        if self.entries.len() >= self.most.0 || self.bytes > self.most.1 {
            return Err(SyncError::Refused(413));
        }
        self.head = Some(head);
        self.next = seq + 1;
        self.entries.push(entry);
        Ok(())
    }

    /// The entries and the head they end at, none for an empty log, which must reach the high
    /// water.
    fn end(self) -> Result<(Vec<Entry>, Option<Head>), SyncError> {
        let head = self.head.filter(|head| head.seq > 0);
        if self
            .high
            .is_some_and(|high| head.is_none_or(|head| head.seq < high.seq))
        {
            return Err(SyncError::Forked);
        }
        Ok((self.entries, head))
    }
}

/// Every entry after `after`, page by page, as one run of this log with no gap that reaches the
/// highest head seen with the same hash there, and the head it ends at.
pub(super) fn entries(
    relay: &Relay<'_>,
    after: u64,
    high: Option<Head>,
) -> Result<(Vec<Entry>, Option<Head>), SyncError> {
    let mut chain = Chain::new(relay.org, relay.log, after, high);
    loop {
        let last = chain.next - 1;
        let page: Page = relay.get(&format!("entries?after={last}"))?;
        let more = page.more;
        // A page that claims more and brings nothing would be asked for without end.
        if more && page.entries.is_empty() {
            return Err(chain.broken(chain.next));
        }
        for entry in page.entries {
            chain.take(entry)?;
        }
        if !more {
            return chain.end();
        }
    }
}

#[cfg(test)]
mod tests {
    use brain_wire::SUITE;

    use super::*;

    fn entry(seq: u64, prev: [u8; 32]) -> Entry {
        Entry {
            suite: SUITE,
            org: Id([1; 16]),
            log: Id([2; 16]),
            seq,
            prev,
            epoch: 1,
            author: [0; 32],
            blobs: Vec::new(),
            payload: vec![0; 10],
            signature: [0; 64],
        }
    }

    #[test]
    fn a_pull_gathers_no_more_than_its_bounds() {
        for most in [(1, 1000), (10, 15)] {
            let mut chain = Chain::new(Id([1; 16]), Id([2; 16]), 0, None);
            chain.most = most;
            let first = entry(1, [0; 32]);
            let second = entry(2, first.hash());
            chain.take(first).unwrap();

            assert_eq!(chain.take(second), Err(SyncError::Refused(413)), "{most:?}");
        }
    }
}
