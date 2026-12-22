//! The entries of a log as the relay serves them, held against what was seen before. Each page is
//! judged as it arrives and let go when the caller is done with it, so a log of any length is read
//! in the room of a page.

use brain_wire::{Entry, Head, Id, Page};

use super::SyncError;
use super::relay::Relay;

/// The run of entries taken so far.
struct Chain {
    org: Id,
    log: Id,
    high: Option<Head>,
    /// The sequence the next entry has.
    next: u64,
    /// The head of what was taken; unknown until the first entry when the run starts past one.
    head: Option<Head>,
}

impl Chain {
    fn new(org: Id, log: Id, after: u64, high: Option<Head>) -> Chain {
        Chain {
            org,
            log,
            high,
            next: after + 1,
            head: (after == 0).then(Head::default),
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
    fn take(&mut self, entry: &Entry) -> Result<(), SyncError> {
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

    /// The head the run ends at, none for an empty log, which must reach the high water.
    fn end(&self) -> Result<Option<Head>, SyncError> {
        let head = self.head.filter(|head| head.seq > 0);
        if self
            .high
            .is_some_and(|high| head.is_none_or(|head| head.seq < high.seq))
        {
            return Err(SyncError::Forked);
        }
        Ok(head)
    }
}

/// Every entry after `after`, page by page, as one unbroken run of this log that reaches the
/// highest head seen with the same hash there.
pub(super) struct Pages<'a> {
    relay: &'a Relay<'a>,
    chain: Chain,
    /// The last sequence to read, or none to read on to the log's end.
    until: Option<u64>,
    done: bool,
}

impl<'a> Pages<'a> {
    pub fn new(relay: &'a Relay<'a>, after: u64, high: Option<Head>) -> Pages<'a> {
        Pages {
            relay,
            chain: Chain::new(relay.org, relay.log, after, high),
            until: None,
            done: false,
        }
    }

    /// The same run again, up to the `head` it was seen to end at and with nothing past it.
    pub fn again(relay: &'a Relay<'a>, after: u64, head: Head) -> Pages<'a> {
        Pages {
            until: Some(head.seq),
            ..Pages::new(relay, after, Some(head))
        }
    }

    pub fn next(&mut self) -> Result<Option<Vec<Entry>>, SyncError> {
        if self.done {
            return Ok(None);
        }
        let last = self.chain.next - 1;
        let mut page: Page = self.relay.get(&format!("entries?after={last}"))?;
        // A page that claims more and brings nothing would be asked for without end.
        if page.more && page.entries.is_empty() {
            return Err(self.chain.broken(self.chain.next));
        }
        if let Some(until) = self.until {
            page.entries.retain(|entry| entry.seq <= until);
        }
        for entry in &page.entries {
            self.chain.take(entry)?;
        }
        self.done = !page.more || self.until.is_some_and(|until| self.chain.next > until);
        if self.done {
            self.chain.end()?;
        }
        Ok(Some(page.entries))
    }

    /// The head the run ended at, once `next` has given its last page. None for an empty log.
    pub fn head(&self) -> Option<Head> {
        self.chain.head.filter(|head| head.seq > 0)
    }
}
