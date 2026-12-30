//! The helper's record of events brain has not stored yet. Every event gets the next number of
//! one sequence and is written here before it is sent, and lines go only when brain acks them, so
//! a restart of either side replays everything above brain's last ack.
//!
//! The first line holds the highest number ever issued, so numbering survives an ack that
//! empties the spool. Lines that are lost are announced in order by one `Lost` event, never by
//! renumbering what follows, so brain's cursor moves past them instead of waiting.

use crate::proto::{Envelope, Event};
use brain_platform::fs::{Privacy, append_to, append_whole, sync_dir, write_atomic};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// The spool's name in the reader's data folder.
pub const FILE: &str = "whatsapp.spool";
/// The lock beside it, held by the reader while it runs and by whoever else takes the spool.
pub const LOCK: &str = "whatsapp.lock";

/// No count reaches this, so nothing above it is read back: it is damage.
const LIMIT: u64 = 1 << 62;
/// The highest ack taken from brain. A renumbering above it, lost spans and all, stays under
/// `LIMIT` and reads back, and no sum here can overflow.
const ACK_LIMIT: u64 = 1 << 60;

/// What a line can grow by when `hello` renumbers it: two numbers, each to 19 digits.
const RENUMBER_ROOM: usize = 40;

#[derive(Serialize, Deserialize)]
struct Head {
    high: u64,
}

pub struct Spool {
    path: PathBuf,
    /// None after a rewrite that couldn't reopen the file, until an append does.
    file: Option<File>,
    /// The highest number ever issued.
    high: u64,
    pending: Vec<Envelope>,
}

impl Spool {
    /// Opens or makes the spool, private to its owner. A torn last line, from a crash mid-write,
    /// was never sent and is dropped. Whole lines from one that doesn't read to the end are
    /// lost, and a `Lost` line in their place says so. The file is mended before anything is
    /// appended to it.
    pub fn open(path: &Path) -> io::Result<Spool> {
        // Tightened first: a link, or a pipe that would never end, is refused unread.
        let (high, mut pending, lost, whole) = if brain_platform::fs::tighten_private_file(path)? {
            read(&std::fs::read(path)?)
        } else {
            (0, Vec::new(), 0, false)
        };
        // Lines are numbered in a row, so the lost ones follow the last good line. The head's
        // number lags on disk (an append raises it only in memory), so the file counts them.
        // With no good line their first number is unknown: the announcement starts at 1, never
        // above the next number brain wants, and ends at a number no lost line passes.
        if lost > 0 {
            let last = pending.last().map_or(high, |e| e.seq.max(high));
            let since = pending.last().map_or(1, |e| e.seq + 1);
            pending.push(Envelope {
                seq: last + lost,
                event: Event::Lost { since },
            });
        }
        let high = pending.last().map_or(high, |e| e.seq.max(high));
        if !whole {
            write_whole(path, high, &pending)?;
        }
        Ok(Spool {
            path: path.to_path_buf(),
            file: Some(append_to(path)?),
            high,
            pending,
        })
    }

    /// Numbers and writes `events`, all or none: a line brain would refuse, or a write that
    /// fails, leaves the spool and its numbering as they were.
    pub fn append(&mut self, events: &[Event]) -> io::Result<Vec<Envelope>> {
        let mut out = Vec::with_capacity(events.len());
        let mut bytes = Vec::new();
        for (n, event) in events.iter().enumerate() {
            let e = Envelope {
                seq: self.high + 1 + n as u64,
                event: event.clone(),
            };
            let line = crate::line::encode(&e);
            if line.len() > crate::line::MAX_LINE - RENUMBER_ROOM {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "an event longer than a line",
                ));
            }
            bytes.extend(line);
            out.push(e);
        }
        let file = match &mut self.file {
            Some(file) => file,
            none => none.insert(append_to(&self.path)?),
        };
        append_whole(file, &self.path, |f| {
            f.write_all(&bytes).and_then(|()| f.sync_data())
        })?;
        self.high += events.len() as u64;
        self.pending.extend(out.iter().cloned());
        Ok(out)
    }

    pub fn pending(&self) -> Vec<Envelope> {
        self.pending.clone()
    }

    /// Drops the lines brain has stored.
    pub fn ack(&mut self, seq: u64) -> io::Result<()> {
        if !self.pending.iter().any(|e| e.seq <= seq) {
            return Ok(());
        }
        let kept: Vec<Envelope> = self
            .pending
            .iter()
            .filter(|e| e.seq > seq)
            .cloned()
            .collect();
        self.rewrite(self.high, kept)
    }

    /// brain's first word on a connection; returns what to send it, in order. brain ahead of
    /// every number issued means the spool was lost; what is pending then moves above brain's
    /// number, so brain doesn't skip it as stored. brain below the oldest line held means lines it
    /// never stored were acked, by a brain since restored from an older backup: a `Lost` line
    /// numbered just below the oldest says so.
    pub fn hello(&mut self, acked: u64) -> io::Result<Vec<Envelope>> {
        let acked = acked.min(ACK_LIMIT);
        if acked > self.high {
            let mut pending = self.pending.clone();
            let mut next = acked + 1;
            for e in &mut pending {
                // A `Lost` line keeps as many numbers as it lost.
                if let Event::Lost { since } = &mut e.event {
                    let span = e.seq - *since;
                    *since = next;
                    next += span;
                }
                e.seq = next;
                next += 1;
            }
            let high = pending.last().map_or(acked, |e| e.seq);
            self.rewrite(high, pending)?;
            return Ok(self.pending());
        }
        self.ack(acked)?;
        // A `Lost` line already speaks for every number from its `since`.
        let low = self
            .pending
            .first()
            .map_or(self.high + 1, |e| match e.event {
                Event::Lost { since } => since,
                _ => e.seq,
            });
        let lost = (acked + 1 < low).then(|| Envelope {
            seq: low - 1,
            event: Event::Lost { since: acked + 1 },
        });
        Ok(lost.into_iter().chain(self.pending()).collect())
    }

    /// Puts the file and then the numbering in place, so a failed write changes neither. Once
    /// the file is in place the numbering is what it holds, and the handle on the old one goes.
    fn rewrite(&mut self, high: u64, pending: Vec<Envelope>) -> io::Result<()> {
        self.rewrite_opening(high, pending, append_to)
    }

    fn rewrite_opening(
        &mut self,
        high: u64,
        pending: Vec<Envelope>,
        open: impl FnOnce(&Path) -> io::Result<File>,
    ) -> io::Result<()> {
        write_whole(&self.path, high, &pending)?;
        self.high = high;
        self.pending = pending;
        self.file = None;
        self.file = Some(open(&self.path)?);
        Ok(())
    }
}

/// The head, the envelopes, how many whole lines were lost, and whether the file is whole:
/// every line read and the last one ended. Lines after one that doesn't read are dropped with
/// it, since an append-only file past a bad line can't be trusted. Of those, every one that was
/// written whole was sent and counts as lost; a torn last line, unended and unreadable, never
/// was.
fn read(bytes: &[u8]) -> (u64, Vec<Envelope>, u64, bool) {
    let mut high = 0;
    let mut pending: Vec<Envelope> = Vec::new();
    let ended = bytes.ends_with(b"\n");
    let mut whole = ended;
    let mut lines = bytes.split(|b| *b == b'\n').filter(|l| !l.is_empty());
    match lines.next().map(serde_json::from_slice::<Head>) {
        Some(Ok(h)) if h.high <= LIMIT => high = h.high,
        _ => whole = false,
    }
    while let Some(line) = lines.next() {
        if let Some(e) = envelope(line, pending.last().map_or(0, |e| e.seq)) {
            pending.push(e);
            continue;
        }
        let dropped: Vec<&[u8]> = std::iter::once(line).chain(lines).collect();
        let last = dropped[dropped.len() - 1];
        let torn = !ended && crate::line::decode::<Envelope>(last).is_err();
        return (
            high,
            pending,
            (dropped.len() - usize::from(torn)) as u64,
            false,
        );
    }
    (high, pending, 0, whole)
}

/// A line of the file, or none when it doesn't read or its numbers can't follow `after`, the
/// line before it: numbers only go up, from 1, and a `Lost` line ends no lower than it starts.
fn envelope(line: &[u8], after: u64) -> Option<Envelope> {
    let e = crate::line::decode::<Envelope>(line).ok()?;
    let since = match e.event {
        Event::Lost { since } => since,
        _ => e.seq,
    };
    (after < since && since <= e.seq && e.seq <= LIMIT).then_some(e)
}

/// Writes the spool to a private file beside it and renames it into place.
fn write_whole(path: &Path, high: u64, pending: &[Envelope]) -> io::Result<()> {
    let mut bytes = crate::line::encode(&Head { high });
    for e in pending {
        bytes.extend(crate::line::encode(e));
    }
    let dir = match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    write_atomic(dir, Path::new(name), &bytes, Privacy::Private)?;
    sync_dir(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The file is replaced before it is reopened, so what is appended after a failed reopen
    /// must land in the new one.
    #[test]
    fn what_is_appended_after_a_reopen_fails_is_still_on_disk() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("s");
        let mut s = Spool::open(&p).unwrap();
        let failed = s.rewrite_opening(7, Vec::new(), |_| Err(io::ErrorKind::Other.into()));
        assert!(failed.is_err());
        let added = s
            .append(&[Event::State {
                state: crate::proto::ConnState::Connected,
            }])
            .unwrap();
        assert_eq!(added[0].seq, 8);
        assert_eq!(Spool::open(&p).unwrap().pending(), added);
    }
}
