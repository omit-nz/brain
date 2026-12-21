//! Reading a log: the chain first, then the control entries, then the files worth fetching.

use std::collections::{BTreeMap, HashMap};

use brain_seal::{Act, Anchor, FileCtx, open_file};
use brain_wire::{Entry, Got, Id, MOST_BLOBS, Want};
use sha2::{Digest, Sha256};

use super::relay::{PARALLEL, Relay};
use super::replay::{Replay, Roster, Step};
use super::{Applied, Pulled, SkipReason, Skipped, SyncError, read, store};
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

/// The team as the control entries held say it is, which a folder's first entry is judged against.
/// None before the team log has been read.
pub(super) fn team(state: &State, keys: &Keys) -> Result<Option<brain_seal::Team>, SyncError> {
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

/// With no `files`, the control entries alone are taken: nothing is fetched or applied.
pub(super) fn pull(
    state: &State,
    relay: &Relay<'_>,
    keys: &Keys,
    files: bool,
) -> Result<Pulled, SyncError> {
    let log = relay.log;
    let high = state.high_water(log).map_err(store)?;
    let cursor = state.cursor(log).map_err(store)?;
    // The entry at the high water is read again, so a head gone back or changed is seen.
    let after = high.map_or(0, |high| cursor.min(high.seq.saturating_sub(1)));
    let (new, head) = read::entries(relay, after, high)?;

    let unmoved = |held| Pulled {
        applied: Vec::new(),
        cursor,
        skipped: Vec::new(),
        held,
    };
    // An empty log has nothing to hold back.
    let Some(head) = head else {
        return Ok(unmoved(false));
    };
    let held_back = |state: &State| {
        state.raise_high_water(log, head).map_err(store)?;
        Ok(unmoved(true))
    };

    let mut control = state.control(log).map_err(store)?;
    control.retain(|entry| entry.seq <= after);
    let all: Vec<&Entry> = control.iter().chain(&new).collect();
    // A partner holds no team log and trusts its folder's first entry by its hash.
    let team_log = log == keys.org;
    let pinned = team_log
        || all
            .first()
            .is_some_and(|e| e.seq == 1 && e.hash() == keys.genesis);
    let team = if pinned { None } else { team(state, keys)? };
    let anchor = match &team {
        Some(team) => Anchor::Team(team),
        None if pinned => Anchor::Pinned(keys.genesis),
        None => return held_back(state),
    };
    let Some(mut replay) = Replay::new(&all, &keys.seed, keys.org, anchor)? else {
        return held_back(state);
    };

    let mut applied = Vec::new();
    let mut skipped = Vec::new();
    let mut puts: BTreeMap<Id, Vec<Put>> = BTreeMap::new();
    let mut taken = Vec::new();
    for entry in all {
        let seq = entry.seq;
        let mut skip = |why| {
            if seq > cursor {
                skipped.push(Skipped {
                    seq,
                    file: None,
                    why,
                });
            }
        };
        match replay.step(entry) {
            Step::Control => taken.push(entry),
            Step::Skip(why) => skip(why),
            Step::Held => return held_back(state),
            Step::Changes(signed) => {
                let unlisted = signed.changes.changes.iter().any(|c| match &c.act {
                    Act::Put { blob, .. } | Act::Canary { blob, .. } => !entry.blobs.contains(blob),
                    Act::Move { .. } | Act::Delete { .. } => false,
                });
                if unlisted {
                    skip(SkipReason::DoesNotOpen);
                    continue;
                }
                if seq <= cursor {
                    continue;
                }
                for change in signed.changes.changes {
                    match &change.act {
                        Act::Put { file, blob, .. } | Act::Canary { file, blob } => {
                            let (file, blob) = (Id(*file), *blob);
                            puts.entry(file).or_default().push(Put {
                                at: applied.len(),
                                seq,
                                epoch: entry.epoch,
                                file,
                                blob,
                            });
                        }
                        // Nothing put before a delete is worth fetching or applying.
                        Act::Delete { file, .. } => {
                            drop_puts(&mut applied, puts.remove(&Id(*file)));
                        }
                        Act::Move { .. } => {}
                    }
                    applied.push(Some(Applied {
                        seq,
                        device: Id(signed.changes.device),
                        at_ms: signed.changes.at_ms,
                        change,
                        body: None,
                    }));
                }
            }
        }
    }

    // Before anything is kept: a pull that finds the history changed writes nothing.
    if replay.roster.is_none() {
        // With no key at all this computer was never given the log; with one, its start is bad.
        return Err(if replay.holds_a_key() {
            SyncError::Forked
        } else {
            SyncError::Removed
        });
    }
    for entry in taken.into_iter().filter(|entry| entry.seq > after) {
        if !state.put_control(entry).map_err(store)? {
            return Err(SyncError::Forked);
        }
    }
    state.raise_high_water(log, head).map_err(store)?;
    if !replay.lists(keys) {
        return Err(SyncError::Removed);
    }

    if !files {
        return Ok(unmoved(false));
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
                    skipped.push(Skipped {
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
        skipped,
        held: false,
    })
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
