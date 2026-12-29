//! Reading a log: the chain first, then the control entries, then the files worth fetching.

use std::collections::{BTreeMap, HashMap, HashSet};

use brain_seal::{Act, Anchor, Change, FileCtx, Team, open_file};
use brain_wire::{Entry, Got, Head, Id, MOST_BLOB_BYTES, MOST_BLOBS, Want};
use sha2::{Digest, Sha256};

use super::read::Chain;
use super::relay::{PARALLEL, Relay};
use super::replay::{Replay, Roster, Step};
use super::{Applied, Pulled, SkipReason, Skipped, SyncError, store};
use crate::folder::safe_path;
use crate::keys::Keys;
use crate::state::State;

/// How many batches a computer a log does not list reads on through, to find what lists it.
const MOST_CARRIED: usize = 100;

/// One change read from the log, not yet opened. Never a probe, which no computer sends.
struct Written {
    seq: u64,
    epoch: u32,
    device: Id,
    at_ms: u64,
    change: Change,
}

impl Written {
    fn blob(&self) -> Option<[u8; 32]> {
        match &self.change.act {
            Act::Put { blob, .. } => Some(*blob),
            Act::Move { .. } | Act::Delete { .. } | Act::Probe { .. } => None,
        }
    }
}

/// A run of entries judged after the control entries held before it.
struct Read<'a> {
    replay: Replay<'a>,
    /// The control entries of the run the state took.
    taken: Vec<&'a Entry>,
    /// Where the run ends: what comes after it a member never signed for, so it is neither kept
    /// nor told and is read again.
    end: Option<Head>,
    changes: Vec<Written>,
    skipped: Vec<Skipped>,
}

impl Read<'_> {
    /// Keeps the control entries, then raises the high water, so a head is never held without the
    /// control entries before it. A run whose start is not the log's writes nothing.
    fn keep(&self, state: &State, log: Id, keys: &Keys) -> Result<(), SyncError> {
        if self.replay.roster.is_none() {
            // With no key at all this computer was never given the log; with one, its start is
            // bad.
            return Err(if self.replay.holds_a_key() {
                SyncError::Forked
            } else {
                SyncError::Removed
            });
        }
        for entry in &self.taken {
            if !state.put_control(entry).map_err(store)? {
                return Err(SyncError::Forked);
            }
        }
        // A key change after its removal does not open for a computer the log does not list, and
        // one let in again has to read it.
        let end = match self.replay.lists(keys) {
            true => self.end,
            false => self.taken.last().map(|entry| head(entry)),
        };
        match end {
            Some(end) => state.raise_high_water(log, end).map_err(store),
            None => Ok(()),
        }
    }
}

fn head(entry: &Entry) -> Head {
    Head {
        seq: entry.seq,
        hash: entry.hash(),
    }
}

/// The highest head seen of `log`. A death can leave a control entry held past the high water, and
/// that was seen too.
fn seen(state: &State, log: Id) -> Result<Option<Head>, SyncError> {
    let high = state.high_water(log).map_err(store)?;
    let held = state.control(log).map_err(store)?.last().map(head);
    Ok(high.into_iter().chain(held).max_by_key(|head| head.seq))
}

/// The team as the control entries held say it is, which a folder's first entry is judged against.
/// None before the team log has been read.
pub(super) fn team(state: &State, keys: &Keys) -> Result<Option<Team>, SyncError> {
    let held = state.control(keys.org).map_err(store)?;
    if held.is_empty() {
        return Ok(None);
    }
    let held: Vec<&Entry> = held.iter().collect();
    let anchor = Anchor::Pinned(keys.genesis);
    let Some(mut replay) = Replay::new(&held, &keys.seed, keys.org, anchor)? else {
        return Ok(None);
    };
    for entry in held {
        replay.step(entry);
    }
    Ok(match replay.roster {
        Some(Roster::Team(team)) => Some(*team),
        _ => None,
    })
}

/// Judges `new` with the control entries of `held` outside it, before and after. The changes after
/// `cursor` are gathered. None where the log is held back until the team log has been read further.
fn judge<'a>(
    team: Option<&'a Team>,
    keys: &Keys,
    held: &'a [Entry],
    new: &'a [Entry],
    cursor: u64,
) -> Result<Option<Read<'a>>, SyncError> {
    let (Some(first), Some(last)) = (new.first(), new.last()) else {
        return Ok(None);
    };
    let span = first.seq..=last.seq;
    let served = |held: &Entry| {
        let at = new.binary_search_by_key(&held.seq, |entry| entry.seq);
        at.is_ok_and(|at| new[at] == *held)
    };
    if held.iter().any(|e| span.contains(&e.seq) && !served(e)) {
        return Err(SyncError::Forked);
    }
    let mut all: Vec<&Entry> = held.iter().filter(|e| !span.contains(&e.seq)).collect();
    all.extend(new);
    all.sort_by_key(|entry| entry.seq);
    // A partner holds no team log and trusts its folder's first entry by its hash.
    let pinned = first.log == keys.org || (all[0].seq == 1 && all[0].hash() == keys.genesis);
    let anchor = match team {
        _ if pinned => Anchor::Pinned(keys.genesis),
        Some(team) => Anchor::Team(team),
        None => return Ok(None),
    };
    let Some(replay) = Replay::new(&all, &keys.seed, keys.org, anchor)? else {
        return Ok(None);
    };
    let mut read = Read {
        replay,
        taken: Vec::new(),
        end: None,
        changes: Vec::new(),
        skipped: Vec::new(),
    };
    for entry in all {
        let step = read.replay.step(entry);
        if !span.contains(&entry.seq) {
            continue;
        }
        read.end = read.replay.vouched;
        let why = match step {
            Step::Held => return Ok(None),
            Step::Control => {
                read.taken.push(entry);
                continue;
            }
            Step::Skip(why) => why,
            Step::Changes(signed) => {
                let signed = signed.changes;
                let changes = signed.changes.into_iter();
                let sent = changes.filter(|change| !matches!(change.act, Act::Probe { .. }));
                let written = sent.map(|change| Written {
                    seq: entry.seq,
                    epoch: entry.epoch,
                    device: Id(signed.device),
                    at_ms: signed.at_ms,
                    change,
                });
                let written: Vec<Written> = written.collect();
                let mut blobs = written.iter().filter_map(Written::blob);
                if blobs.all(|blob| entry.blobs.contains(&blob)) {
                    if entry.seq > cursor {
                        read.changes.extend(written);
                    }
                    continue;
                }
                SkipReason::DoesNotOpen
            }
        };
        if entry.seq > cursor {
            read.skipped.push(Skipped {
                seq: entry.seq,
                file: None,
                why,
            });
        }
    }
    Ok(Some(read))
}

/// The team a log is judged against, none for the team log itself.
fn judged_by(state: &State, relay: &Relay<'_>, keys: &Keys) -> Result<Option<Team>, SyncError> {
    match relay.log == keys.org {
        true => Ok(None),
        false => team(state, keys),
    }
}

/// Takes every control entry the log has past the highest head seen, to its end, a batch at a time
/// and no file. True where the log is held back until the team log has been read further.
pub(super) fn control(state: &State, relay: &Relay<'_>, keys: &Keys) -> Result<bool, SyncError> {
    let team = judged_by(state, relay, keys)?;
    let high = seen(state, relay.log)?;
    // The entry at the high water is read again, so a head gone back or changed is seen.
    let mut chain = Chain::new(relay, high.map_or(0, |high| high.seq - 1), high);
    let mut end = 0;
    let mut kept: Vec<Entry> = Vec::new();
    let mut carried = 0;
    loop {
        let (new, more) = chain.batch(relay)?;
        kept.extend(new);
        // An empty log has nothing to hold back.
        if kept.is_empty() {
            return Ok(false);
        }
        let held = state.control(relay.log).map_err(store)?;
        let Some(read) = judge(team.as_ref(), keys, &held, &kept, u64::MAX)? else {
            return Ok(true);
        };
        if more && !read.replay.lists(keys) {
            // What lists this computer, or lists it again, may be further on, and is judged by
            // the operations before it. Nothing is kept yet, so the high water passes no key
            // change that did not open. The bound is on all that is carried, whatever a batch
            // holds.
            drop(read);
            kept.retain(|entry| entry.blobs.is_empty());
            // All but the last, as `Most::is_full` counts, so no batch is past the bound by its
            // last entry.
            let before_last = kept.iter().rev().skip(1);
            let bytes: usize = before_last.map(|entry| entry.payload.len()).sum();
            carried += 1;
            if carried >= MOST_CARRIED
                || kept.len() > relay.most.carried_entries
                || bytes > relay.most.carried_bytes
            {
                return Err(SyncError::Refused(413));
            }
            continue;
        }
        read.keep(state, relay.log, keys)?;
        let before = std::mem::replace(&mut end, read.end.map_or(0, |end| end.seq));
        // A batch in which no member signed anything is no log that goes on.
        if !more || end <= before {
            return match read.replay.lists(keys) {
                true => Ok(false),
                false => Err(SyncError::Removed),
            };
        }
        drop(read);
        kept.clear();
    }
}

/// Where a pull starts: after what is applied, and short of the high water, whose entry is read
/// again.
fn start(high: Option<Head>, cursor: u64) -> u64 {
    high.map_or(0, |high| cursor.min(high.seq.saturating_sub(1)))
}

pub(super) fn pull(state: &State, relay: &Relay<'_>, keys: &Keys) -> Result<Pulled, SyncError> {
    let log = relay.log;
    let high = seen(state, log)?;
    let cursor = state.cursor(log).map_err(store)?;
    let after = start(high, cursor);
    let mut chain = Chain::new(relay, after, high);
    let (new, cut) = chain.batch(relay)?;

    let unmoved = |held| Pulled {
        applied: Vec::new(),
        cursor,
        skipped: Vec::new(),
        held,
        more: false,
    };
    if new.is_empty() {
        return Ok(unmoved(false));
    }
    // What the log says at its end decides whether this computer is still given it, and its key
    // may be past this batch.
    if cut {
        if control(state, relay, keys)? {
            return Ok(unmoved(true));
        }
        // A relay that has just served a batch and now says the log is empty.
        let high = seen(state, log)?;
        chain.reach(relay, &new, high.ok_or(SyncError::Refused(400))?)?;
    }
    let team = judged_by(state, relay, keys)?;
    let held = state.control(log).map_err(store)?;
    let Some(read) = judge(team.as_ref(), keys, &held, &new, cursor)? else {
        return Ok(unmoved(true));
    };
    read.keep(state, log, keys)?;
    let Read {
        replay,
        end,
        mut changes,
        mut skipped,
        ..
    } = read;
    if !replay.lists(keys) {
        return Err(SyncError::Removed);
    }

    let mut end = end.map_or(cursor, |end| end.seq.max(cursor));
    // Only where the next pull starts further on than this one did, so pulls never go round.
    let mut more = cut && start(seen(state, log)?, end) > after;
    // What a computer the team let go wrote may be from before, so it is neither applied nor
    // stepped past until the folder revokes it.
    let gone = |change: &&Written| replay.lists_let_go(team.as_ref(), change.device.0);
    if let Some(first) = changes.iter().find(gone) {
        end = first.seq - 1;
        more = false;
        changes.retain(|change| change.seq <= end);
    }
    let files = open_files(relay, &replay, changes)?;
    if let Some(stopped) = files.stopped {
        end = stopped - 1;
        more = true;
    }
    skipped.retain(|skip| skip.seq <= end);
    skipped.extend(files.skipped);
    Ok(Pulled {
        applied: files.applied,
        cursor: end,
        skipped,
        held: false,
        more,
    })
}

/// The changes of a run with their files opened.
struct Files {
    applied: Vec<Applied>,
    skipped: Vec<Skipped>,
    /// The sequence the files stopped before, where they came to more than the bound.
    stopped: Option<u64>,
}

/// Fetches and opens what `changes` put: the last put of each file, and the one before only where
/// that does not open. Past `Most::bodies` it ends before the first entry still missing a file, and
/// what is left is worked out again as a run of its own, since a later put no longer replaces an
/// earlier one. It never ends before the first entry, so every pull moves on.
fn open_files(
    relay: &Relay<'_>,
    replay: &Replay<'_>,
    mut changes: Vec<Written>,
) -> Result<Files, SyncError> {
    let mut blobs = HashMap::new();
    let mut stopped: Option<u64> = None;
    loop {
        let missing = match open_run(relay, replay, &changes, &mut blobs)? {
            Ok(files) => return Ok(Files { stopped, ..files }),
            Err(missing) => missing,
        };
        // Halved from the second time on, so puts of one file in every entry end soon.
        let first = changes[0].seq;
        let end = stopped.map_or(missing, |end| {
            missing.min(first + (end - first).div_ceil(2))
        });
        stopped = Some(end);
        changes.retain(|change| change.seq < end);
        let named: HashSet<[u8; 32]> = changes.iter().filter_map(Written::blob).collect();
        blobs.retain(|hash, _| named.contains(hash));
    }
}

/// `open_files` over one run, or the sequence of the first entry it had no room for.
fn open_run(
    relay: &Relay<'_>,
    replay: &Replay<'_>,
    changes: &[Written],
    blobs: &mut HashMap<[u8; 32], Vec<u8>>,
) -> Result<Result<Files, u64>, SyncError> {
    let mut applied: Vec<Option<Applied>> = Vec::new();
    // Where each file's puts are in `changes`.
    let mut puts: BTreeMap<Id, Vec<usize>> = BTreeMap::new();
    for (at, written) in changes.iter().enumerate() {
        match &written.change.act {
            Act::Put { file, .. } => puts.entry(Id(*file)).or_default().push(at),
            // Nothing put before a delete is worth fetching or applying.
            Act::Delete { file, .. } => drop_puts(&mut applied, puts.remove(&Id(*file))),
            Act::Move { .. } | Act::Probe { .. } => {}
        }
        applied.push(Some(Applied {
            seq: written.seq,
            device: written.device,
            at_ms: written.at_ms,
            change: written.change.clone(),
            body: None,
        }));
    }
    let mut skipped = Vec::new();
    while !puts.is_empty() {
        let mut wanted: Vec<(Id, usize)> = Vec::new();
        for (file, versions) in &mut puts {
            wanted.extend(versions.pop().map(|at| (*file, at)));
        }
        let mut want: Vec<(u64, [u8; 32])> = wanted
            .iter()
            .filter_map(|(_, at)| Some((changes[*at].seq, changes[*at].blob()?)))
            .collect();
        want.sort_unstable();
        if let Some(missing) = fetch(relay, want, changes[0].seq, blobs)? {
            return Ok(Err(missing));
        }
        for (file, at) in wanted {
            let written = &changes[at];
            let ctx = FileCtx {
                org: relay.org.0,
                log: relay.log.0,
                epoch: written.epoch,
                file_id: file.0,
            };
            let body = replay.key(written.epoch).and_then(|key| {
                let hash = written.blob()?;
                open_file(key, &ctx, blobs.get(&hash)?, hash).ok()
            });
            match body {
                Some(body) => {
                    if let Some(change) = applied[at].as_mut() {
                        change.body = Some(body);
                    }
                    // One with a path no folder can hold is not applied, so the one before is.
                    let taken = match &written.change.act {
                        Act::Put { path, .. } => safe_path(path).is_ok(),
                        _ => true,
                    };
                    if taken {
                        drop_puts(&mut applied, puts.remove(&file));
                    }
                }
                None => {
                    applied[at] = None;
                    skipped.push(Skipped {
                        seq: written.seq,
                        file: Some(file),
                        why: SkipReason::DoesNotOpen,
                    });
                }
            }
        }
        puts.retain(|_, versions| !versions.is_empty());
    }
    Ok(Ok(Files {
        applied: applied.into_iter().flatten().collect(),
        skipped,
        stopped: None,
    }))
}

/// Takes the changes of puts that a later change made pointless out of what is applied.
fn drop_puts(applied: &mut [Option<Applied>], puts: Option<Vec<usize>>) {
    for at in puts.into_iter().flatten() {
        applied[at] = None;
    }
}

/// Brings every blob of `want`, each with its entry's sequence and in that order, into `blobs`,
/// asked for again while the relay leaves some out. One it will not serve fails the pull, so no
/// cursor passes a file that never arrived. Once `blobs` is full it says the first entry still
/// missing one, unless that is `first`.
fn fetch(
    relay: &Relay<'_>,
    mut want: Vec<(u64, [u8; 32])>,
    first: u64,
    blobs: &mut HashMap<[u8; 32], Vec<u8>>,
) -> Result<Option<u64>, SyncError> {
    let mut held: usize = blobs.values().map(Vec::len).sum();
    let mut asked = HashSet::new();
    want.retain(|(_, hash)| !blobs.contains_key(hash) && asked.insert(*hash));
    while let Some((seq, _)) = want.first() {
        let room = relay.most.bodies.saturating_sub(held);
        if room == 0 && *seq > first {
            return Ok(Some(*seq));
        }
        let hashes: Vec<[u8; 32]> = want.iter().map(|(_, hash)| *hash).collect();
        let before = want.len();
        // Each reply holds up to `MOST_BLOB_BYTES`.
        let requests = (room / MOST_BLOB_BYTES).clamp(1, PARALLEL);
        for blob in side_by_side(relay, &hashes, requests)?
            .into_iter()
            .flat_map(|got| got.blobs)
        {
            let hash: [u8; 32] = Sha256::digest(&blob).into();
            if asked.remove(&hash) {
                held += blob.len();
                blobs.insert(hash, blob);
            }
        }
        want.retain(|(_, hash)| asked.contains(hash));
        if want.len() == before {
            return Err(SyncError::Refused(404));
        }
    }
    Ok(None)
}

/// Asks for `want` on up to `requests` requests at once, each naming its own hashes.
fn side_by_side(
    relay: &Relay<'_>,
    want: &[[u8; 32]],
    requests: usize,
) -> Result<Vec<Got>, SyncError> {
    std::thread::scope(|scope| {
        let running: Vec<_> = want
            .chunks(MOST_BLOBS)
            .take(requests)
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
