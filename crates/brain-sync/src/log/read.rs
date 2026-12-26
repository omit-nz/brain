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
    /// The head of what was taken; unknown until the first entry when the run starts past one.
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
            head: (after == 0).then(Head::default),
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
        self.head = Some(head);
        self.next = seq + 1;
        self.entries.push(entry);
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

    /// The next batch, page by page, as one run with no gap onto the batch before it, and whether
    /// it stopped at `Relay::most` with the log going on. The last batch reaches the highest head
    /// seen, and any that passes it has the same hash there.
    pub fn batch(&mut self, relay: &Relay<'_>) -> Result<(Vec<Entry>, bool), SyncError> {
        self.bytes = 0;
        loop {
            let last = self.next - 1;
            let page: Page = relay.get(&format!("entries?after={last}"))?;
            // A page that claims more and brings nothing would be asked for without end.
            if page.more && page.entries.is_empty() {
                return Err(self.broken(self.next));
            }
            for entry in page.entries {
                if self.entries.len() >= relay.most.entries || self.bytes >= relay.most.bytes {
                    return Ok((std::mem::take(&mut self.entries), true));
                }
                self.take(entry)?;
            }
            if !page.more {
                self.end()?;
                return Ok((std::mem::take(&mut self.entries), false));
            }
        }
    }
}
