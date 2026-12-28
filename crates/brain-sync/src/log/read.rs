//! The entries of a log as the relay serves them, held against what was seen before. Each page is
//! judged as it arrives, so a relay cannot make this computer gather what does not chain.

use brain_wire::{Entry, Head, Id, Page};

use super::SyncError;
use super::relay::Relay;

/// The run of entries read so far, a batch at a time.
pub(super) struct Chain {
    org: Id,
    log: Id,
    high: Option<Head>,
    /// The sequence the next entry has.
    next: u64,
    /// The head of what was taken; unknown until the first entry when the run starts past one and
    /// not at the highest head seen.
    head: Option<Head>,
    entries: Vec<Entry>,
    bytes: usize,
}

impl Chain {
    /// The entries of `relay`'s log after `after`, held to `high`, the highest head seen.
    pub fn new(relay: &Relay<'_>, after: u64, high: Option<Head>) -> Chain {
        Chain {
            org: relay.org,
            log: relay.log,
            high,
            next: after + 1,
            head: match high {
                Some(high) if high.seq == after => Some(high),
                _ => (after == 0).then(Head::default),
            },
            entries: Vec::new(),
            bytes: 0,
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

    /// Moves past the next entry. The first one's back hash is not checked when the run starts past
    /// one below the high water, so a run is the log's only once it has reached the high water, whose hash commits to
    /// every entry before.
    fn follow(&mut self, entry: &Entry) -> Result<(), SyncError> {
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
            .is_none_or(|mut before| before.extend(entry).is_ok());
        let changed = self
            .high
            .is_some_and(|high| high.seq == seq && high.hash != head.hash);
        if !follows || changed {
            return Err(self.broken(seq));
        }
        self.head = Some(head);
        self.next = seq + 1;
        Ok(())
    }

    /// Whether the log ends here, which it may not do below the high water.
    fn end(&self) -> Result<(), SyncError> {
        let short = |high: Head| self.head.is_none_or(|head| head.seq < high.seq);
        if self.high.is_some_and(short) {
            return Err(SyncError::Forked);
        }
        Ok(())
    }

    /// The head of what was read.
    pub fn head(&self) -> Option<Head> {
        self.head
    }

    /// The bytes the last batch held.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    fn page(&self, relay: &Relay<'_>) -> Result<Page, SyncError> {
        let last = self.next - 1;
        let page: Page = relay.get(&format!("entries?after={last}"))?;
        // A page that claims more and brings nothing would be asked for without end.
        if page.more && page.entries.is_empty() {
            return Err(SyncError::Refused(400));
        }
        Ok(page)
    }

    /// The next batch, page by page, as one run with no gap onto the batch before it, and whether
    /// it stopped at `Relay::most` with the log going on. The last batch reaches the highest head
    /// seen, and any that passes it has the same hash there. One that stopped short of it is tied
    /// to nothing until `reach`.
    pub fn batch(&mut self, relay: &Relay<'_>) -> Result<(Vec<Entry>, bool), SyncError> {
        self.bytes = 0;
        loop {
            let page = self.page(relay)?;
            for entry in page.entries {
                if relay.most.is_full(self.entries.len(), self.bytes) {
                    return Ok((std::mem::take(&mut self.entries), true));
                }
                self.follow(&entry)?;
                self.bytes += entry.payload.len() + 32 * entry.blobs.len();
                self.entries.push(entry);
            }
            if !page.more {
                self.end()?;
                return Ok((std::mem::take(&mut self.entries), false));
            }
        }
    }

    /// Reads on from `batch`, the first of this run, to `high` and keeps nothing of it, so that
    /// `batch` is known to be the start of the log that ends there.
    pub fn reach(
        &mut self,
        relay: &Relay<'_>,
        batch: &[Entry],
        high: Head,
    ) -> Result<(), SyncError> {
        self.high = Some(high);
        let at_high = batch.iter().find(|entry| entry.seq == high.seq);
        if at_high.is_some_and(|entry| entry.hash() != high.hash) {
            return Err(SyncError::Forked);
        }
        while self.next <= high.seq {
            let page = self.page(relay)?;
            for entry in &page.entries {
                if self.next > high.seq {
                    break;
                }
                self.follow(entry)?;
            }
            if !page.more {
                break;
            }
        }
        self.end()
    }
}
