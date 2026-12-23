//! Reading a log in two passes: every page once for what gives keys, then again to judge it entry by
//! entry, and only at its head the files worth fetching.

use std::collections::{BTreeMap, HashMap, HashSet};

use brain_seal::{Act, Anchor, Change, FileCtx, LogKeys, open_file};
use brain_wire::{Entry, Got, Head, Id, MOST_BLOBS, Want};
use sha2::{Digest, Sha256};

use super::read::Pages;
use super::relay::{PARALLEL, Relay};
use super::replay::{Replay, Roster, Step, gather};
use super::{Applied, Pulled, SkipReason, Skipped, SyncError, store};
use crate::keys::Keys;
use crate::state::State;

/// A change that puts a blob, and what opens it.
struct Put {
    /// Where its change is in `Pulled::applied`.
    at: usize,
    seq: u64,
    epoch: u32,
    file: Id,
    blob: [u8; 32],
}

/// The control entries held of a log, judged in both passes. None means the log is held, and
/// `Forked` that its first entry is not one it could have started with.
pub(super) fn replay<'a>(
    held: &[Entry],
    keys: &Keys,
    anchor: Anchor<'a>,
) -> Result<Option<Replay<'a>>, SyncError> {
    let mut found = LogKeys::new(&keys.seed, keys.org.0);
    gather(&mut found, held);
    let mut replay = Replay::new(found, anchor);
    for entry in held {
        match replay.step(entry) {
            Step::Held => return Ok(None),
            Step::Newer => return Err(SyncError::Outdated),
            _ => {}
        }
    }
    if replay.bad_start {
        return Err(SyncError::Forked);
    }
    Ok(Some(replay))
}

/// The team as the control entries held say it is, which a folder's first entry is judged against.
/// None before the team log has been read.
pub(super) fn team(state: &State, keys: &Keys) -> Result<Option<brain_seal::Team>, SyncError> {
    let held = state.control(keys.org).map_err(store)?;
    let replay = replay(&held, keys, Anchor::Pinned(keys.genesis))?;
    Ok(match replay.and_then(|replay| replay.roster) {
        Some(Roster::Team(team)) => Some(*team),
        _ => None,
    })
}

/// A log read whole, up to an entry, and judged with whatever keys it gives.
pub(super) struct Scan {
    /// Its state after the last entry before the bound.
    pub replay: Replay<'static>,
    /// The control entries the state took.
    pub taken: Vec<Entry>,
    /// The head of the whole log.
    pub head: Head,
    /// The first rotation past the last epoch reached, which these keys cannot follow.
    pub lost: Option<u64>,
}

/// Reads `relay.log` from its first entry and judges every entry before `until`, writing nothing.
pub(super) fn scan(
    state: &State,
    relay: &Relay<'_>,
    keys: &Keys,
    until: u64,
) -> Result<Scan, SyncError> {
    let mut found = LogKeys::new(&keys.seed, keys.org.0);
    let mut pages = Pages::new(relay, 0, state.high_water(relay.log).map_err(store)?);
    while let Some(page) = pages.next()? {
        gather(&mut found, page.iter().filter(|entry| entry.seq < until));
    }
    let head = pages.head().ok_or(SyncError::Conflict)?;
    found.settle(relay.log.0);
    let team = match relay.log == keys.org {
        true => None,
        false => Some(team(state, keys)?.ok_or(SyncError::Conflict)?),
    };
    let anchor = match &team {
        Some(team) => Anchor::Team(team),
        None => Anchor::Pinned(keys.genesis),
    };
    let mut replay = Replay::new(found, anchor);
    let (mut taken, mut lost) = (Vec::new(), Vec::new());
    let mut pages = Pages::again(relay, 0, head);
    while let Some(page) = pages.next()? {
        for entry in page.into_iter().filter(|entry| entry.seq < until) {
            match replay.step(&entry) {
                Step::Control | Step::Void { .. } => taken.push(entry),
                Step::Lost(_) => lost.push((entry.seq, entry.epoch)),
                Step::Newer => return Err(SyncError::Outdated),
                Step::Held => return Err(SyncError::Conflict),
                Step::Changes(_) | Step::Skip(_) => {}
            }
        }
    }
    let reached = replay.epoch().ok_or(SyncError::Removed)?;
    let past = lost.iter().find(|(_, epoch)| *epoch > reached);
    Ok(Scan {
        lost: past.map(|(seq, _)| *seq),
        replay: replay.judged(),
        taken,
        head,
    })
}

/// Which epochs this computer had a key of when it read a log before.
type Had = HashSet<u32>;

/// What a reading of a log came to.
enum Read {
    Done(Pulled),
    /// What was read before must be read again: a rotation could not be followed, or a void took
    /// back an entry already applied.
    FromTheStart(Had),
}

/// With no `files`, the control entries alone are taken: nothing is fetched or applied.
pub(super) fn pull(
    state: &State,
    relay: &Relay<'_>,
    keys: &Keys,
    files: bool,
) -> Result<Pulled, SyncError> {
    let high = state.high_water(relay.log).map_err(store)?;
    let cursor = state.cursor(relay.log).map_err(store)?;
    let reading = |had| Reading {
        state,
        relay,
        keys,
        files,
        high,
        cursor,
        had,
        changes: Vec::new(),
        skipped: Vec::new(),
        taken: Vec::new(),
        again: false,
        restored: HashSet::new(),
    };
    // Once in a pull: what cannot be followed with the whole log in hand is skipped.
    let again = match reading(None).read()? {
        Read::Done(pulled) => return Ok(pulled),
        Read::FromTheStart(had) => had,
    };
    match reading(Some(again)).read()? {
        Read::Done(pulled) => Ok(pulled),
        Read::FromTheStart(_) => Err(SyncError::Conflict),
    }
}

/// A change read, before anything is fetched for it.
struct Taken {
    seq: u64,
    epoch: u32,
    device: Id,
    at_ms: u64,
    change: Change,
    /// Whether this pull applies it: not one applied before.
    fresh: bool,
}

/// One reading of a log.
struct Reading<'a> {
    state: &'a State,
    relay: &'a Relay<'a>,
    keys: &'a Keys,
    files: bool,
    high: Option<Head>,
    cursor: u64,
    /// Set where the log is read from its first entry a second time.
    had: Option<Had>,
    changes: Vec<Taken>,
    skipped: Vec<Skipped>,
    /// The control entries the state took.
    taken: Vec<Entry>,
    /// Whether something read calls for the entries before this reading.
    again: bool,
    /// The files a void took a change of back from after it was applied.
    restored: HashSet<Id>,
}

fn file_of(change: &Change) -> Id {
    match &change.act {
        Act::Put { file, .. }
        | Act::Canary { file, .. }
        | Act::Move { file, .. }
        | Act::Delete { file, .. } => Id(*file),
    }
}

impl Reading<'_> {
    fn unmoved(&self, held: bool) -> Pulled {
        Pulled {
            applied: Vec::new(),
            cursor: self.cursor,
            skipped: Vec::new(),
            held,
        }
    }

    fn raise(&self, head: Head) -> Result<(), SyncError> {
        let raised = self.state.raise_high_water(self.relay.log, head);
        raised.map_err(store)
    }

    fn read(mut self) -> Result<Read, SyncError> {
        let (state, relay, keys, log) = (self.state, self.relay, self.keys, self.relay.log);
        // The entry at the high water is read again, so a head gone back or changed is seen.
        let after = match self.had {
            Some(_) => 0,
            None => self
                .high
                .map_or(0, |high| self.cursor.min(high.seq.saturating_sub(1))),
        };
        // And the one before what is judged, which a void is held to.
        let from = after.saturating_sub(1);

        let mut found = LogKeys::new(&keys.seed, keys.org.0);
        let mut pages = Pages::new(relay, from, self.high);
        let mut first = None;
        let mut only: Option<Vec<Entry>> = None;
        let mut read = 0;
        while let Some(page) = pages.next()? {
            gather(&mut found, &page);
            if from == 0 && read == 0 {
                first = page.first().map(Entry::hash);
            }
            read += 1;
            only = (read == 1).then_some(page);
        }
        // An empty log has nothing to hold back.
        let Some(head) = pages.head() else {
            return Ok(Read::Done(self.unmoved(false)));
        };
        found.settle(log.0);
        let mut control = state.control(log).map_err(store)?;
        control.retain(|entry| entry.seq <= after);
        gather(&mut found, &control);

        // A partner holds no team log and trusts its folder's first entry by its hash.
        let first = control.first().map(Entry::hash).or(first);
        let pinned = log == keys.org || first == Some(keys.genesis);
        let team = if pinned { None } else { team(state, keys)? };
        let anchor = match &team {
            Some(team) => Anchor::Team(team),
            None if pinned => Anchor::Pinned(keys.genesis),
            None => {
                self.raise(head)?;
                return Ok(Read::Done(self.unmoved(true)));
            }
        };
        let mut replay = Replay::new(found, anchor);
        for entry in &control {
            replay.step(entry);
        }
        let mut pages = Pages::again(relay, from, head);
        while let Some(page) = match only.take() {
            Some(page) => Some(page),
            None if read == 1 => None,
            None => pages.next()?,
        } {
            for entry in page {
                if entry.seq <= after {
                    replay.pass(&entry);
                    continue;
                }
                match self.judge(&mut replay, entry) {
                    Step::Held => {
                        self.raise(head)?;
                        return Ok(Read::Done(self.unmoved(true)));
                    }
                    Step::Newer => {
                        // Kept, so the folders of the team stop too.
                        self.keep(after)?;
                        self.raise(head)?;
                        return Err(SyncError::Outdated);
                    }
                    _ => {}
                }
            }
        }
        if self.again && self.files && after > 0 {
            return Ok(Read::FromTheStart(replay.epochs().collect()));
        }

        // Before anything is kept: a pull that finds the history changed writes nothing.
        if replay.roster.is_none() {
            // With no key at all this computer was never given the log; with one, its start is bad.
            return Err(if replay.bad_start {
                SyncError::Forked
            } else {
                SyncError::Removed
            });
        }
        self.keep(after)?;
        self.raise(head)?;
        if !replay.lists(keys) {
            return Err(SyncError::Removed);
        }
        if !self.files {
            return Ok(Read::Done(self.unmoved(false)));
        }
        self.apply(&replay, head).map(Read::Done)
    }

    /// Keeps the control entries taken, so a later pull starts from them.
    fn keep(&self, after: u64) -> Result<(), SyncError> {
        for entry in self.taken.iter().filter(|entry| entry.seq > after) {
            if !self.state.put_control(entry).map_err(store)? {
                return Err(SyncError::Forked);
            }
        }
        Ok(())
    }

    /// Takes one entry into what is read so far.
    fn judge(&mut self, replay: &mut Replay<'_>, entry: Entry) -> Step {
        let (seq, epoch) = (entry.seq, entry.epoch);
        // Applied before, or left out for want of a key this reading has.
        let fresh = seq > self.cursor || self.had.as_ref().is_some_and(|had| !had.contains(&epoch));
        let mut step = replay.step(&entry);
        if let Step::Changes(signed) = &step {
            let unlisted = signed.changes.changes.iter().any(|c| match &c.act {
                Act::Put { blob, .. } | Act::Canary { blob, .. } => !entry.blobs.contains(blob),
                Act::Move { .. } | Act::Delete { .. } => false,
            });
            if unlisted {
                step = Step::Skip(SkipReason::DoesNotOpen);
            }
        }
        match &step {
            Step::Control | Step::Newer => self.taken.push(entry),
            Step::Void { from, epoch } => {
                self.void(*from, *epoch, seq);
                self.taken.push(entry);
            }
            Step::Lost(_) => self.again |= seq > self.cursor,
            _ => {}
        }
        let why = match &step {
            Step::Skip(why) | Step::Lost(why) => Some(*why),
            _ => None,
        };
        if let Some(why) = why.filter(|_| seq > self.cursor) {
            self.skipped.push(Skipped {
                seq,
                file: None,
                why,
            });
        }
        // What was applied before is kept only where a void may give it back.
        if let Step::Changes(signed) = &step
            && (fresh || self.had.is_some())
        {
            let changes = &signed.changes;
            self.changes
                .extend(changes.changes.iter().map(|change| Taken {
                    seq,
                    epoch,
                    device: Id(changes.device),
                    at_ms: changes.at_ms,
                    change: change.clone(),
                    fresh,
                }));
        }
        step
    }

    /// A void at `seq` took back every entry from `from` on, and every epoch above `epoch`: what was
    /// written under one counts for nobody, and a file already changed by it is given back what it
    /// held before.
    fn void(&mut self, from: u64, epoch: u32, seq: u64) {
        if seq > self.cursor && from <= self.cursor {
            self.again = true;
        }
        let gone = |change: &Taken| change.seq >= from && change.epoch > epoch;
        let applied = self.changes.iter().filter(|c| gone(c) && !c.fresh);
        let files = applied.map(|c| file_of(&c.change)).collect::<Vec<_>>();
        self.changes.retain(|change| !gone(change));
        // One this pull is the first to read. An older one was dealt with when it was read.
        if seq > self.cursor {
            self.restored.extend(files);
        }
    }

    /// Fetches the last put of each file and says what is to be applied.
    fn apply(mut self, replay: &Replay<'_>, head: Head) -> Result<Pulled, SyncError> {
        let (relay, keys, log) = (self.relay, self.keys, self.relay.log);
        // Its text stays on disk under no row, so it is kept beside what is written there.
        for file in &self.restored {
            self.state.forget_file(log, *file).map_err(store)?;
        }
        let mut applied: Vec<Option<Applied>> = Vec::new();
        let mut puts: BTreeMap<Id, Vec<Put>> = BTreeMap::new();
        for taken in std::mem::take(&mut self.changes) {
            let file = file_of(&taken.change);
            if !taken.fresh && !self.restored.contains(&file) {
                continue;
            }
            match &taken.change.act {
                Act::Put { blob, .. } | Act::Canary { blob, .. } => {
                    puts.entry(file).or_default().push(Put {
                        at: applied.len(),
                        seq: taken.seq,
                        epoch: taken.epoch,
                        file,
                        blob: *blob,
                    });
                }
                // Nothing put before a delete is worth fetching or applying.
                Act::Delete { .. } => drop_puts(&mut applied, puts.remove(&file)),
                Act::Move { .. } => {}
            }
            applied.push(Some(Applied {
                seq: taken.seq,
                device: taken.device,
                at_ms: taken.at_ms,
                change: taken.change,
                body: None,
            }));
        }

        // The last put of each file, and the one before only where that does not open.
        while !puts.is_empty() {
            let mut wanted: Vec<Put> = Vec::new();
            puts.retain(|_, versions| {
                wanted.extend(versions.pop());
                !versions.is_empty()
            });
            let blobs = fetch(relay, &wanted)?;
            let mut opened = Vec::new();
            for put in wanted {
                let ctx = FileCtx {
                    org: keys.org.0,
                    log: log.0,
                    epoch: put.epoch,
                    file_id: put.file.0,
                };
                let body = replay
                    .key(put.epoch)
                    .zip(blobs.get(&put.blob))
                    .and_then(|(key, blob)| open_file(key, &ctx, blob, put.blob).ok());
                match body {
                    Some(body) => {
                        if let Some(change) = applied[put.at].as_mut() {
                            change.body = Some(body);
                        }
                        opened.push(put.file);
                    }
                    None => {
                        applied[put.at] = None;
                        self.skipped.push(Skipped {
                            seq: put.seq,
                            file: Some(put.file),
                            why: SkipReason::DoesNotOpen,
                        });
                    }
                }
            }
            for file in opened {
                drop_puts(&mut applied, puts.remove(&file));
            }
        }

        Ok(Pulled {
            applied: applied.into_iter().flatten().collect(),
            cursor: head.seq,
            skipped: self.skipped,
            held: false,
        })
    }
}

/// Takes the changes of puts that a later change made pointless out of what is applied.
fn drop_puts(applied: &mut [Option<Applied>], puts: Option<Vec<Put>>) {
    for put in puts.into_iter().flatten() {
        applied[put.at] = None;
    }
}

/// Every blob the puts name, asked for again while the relay leaves some out. One it will not
/// serve fails the pull, so no cursor passes a file that never arrived.
fn fetch(relay: &Relay<'_>, puts: &[Put]) -> Result<HashMap<[u8; 32], Vec<u8>>, SyncError> {
    let mut want: Vec<[u8; 32]> = puts.iter().map(|put| put.blob).collect();
    want.sort_unstable();
    want.dedup();
    let mut got = HashMap::new();
    while !want.is_empty() {
        let before = want.len();
        let replies = side_by_side(relay, &want)?;
        for blob in replies.into_iter().flat_map(|got| got.blobs) {
            let hash: [u8; 32] = Sha256::digest(&blob).into();
            if let Ok(at) = want.binary_search(&hash) {
                want.remove(at);
                got.insert(hash, blob);
            }
        }
        if want.len() == before {
            return Err(SyncError::Refused(404));
        }
    }
    Ok(got)
}

/// Asks for `want` on up to `PARALLEL` requests at once, each naming its own hashes.
fn side_by_side(relay: &Relay<'_>, want: &[[u8; 32]]) -> Result<Vec<Got>, SyncError> {
    std::thread::scope(|scope| {
        let running: Vec<_> = want
            .chunks(MOST_BLOBS)
            .take(PARALLEL)
            .map(|hashes| {
                let hashes = hashes.to_vec();
                scope.spawn(move || relay.post("b/get", &Want { hashes }))
            })
            .collect();
        running
            .into_iter()
            .map(|fetch| fetch.join().expect("a fetch does not panic"))
            .collect()
    })
}
