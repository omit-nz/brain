//! Writing a log: catch its epoch up, seal each file, upload the blobs, then commit the changes.

use brain_seal::{
    Act, Canonical, Change, Changes, Clear, EpochKey, FileCtx, FolderOp, IdentityKey, MOST_CHANGES,
    Op, Payload, Sealed, SignedChanges, SignedOp, TeamOp, seal_file, seal_payload,
};
use brain_wire::{
    AccessState, Blobs, Commit, Entry, Head, Id, MOST_BLOB_BYTES, MOST_BLOBS, MOST_ENTRY_BYTES,
    SUITE, Stored, Wire,
};
use sha2::{Digest, Sha256};

use super::relay::{Relay, now_ms};
use super::replay::{Replay, Roster, position};
use super::{Local, Pushed, SyncError, store};
use crate::keys::Keys;
use crate::state::State;

/// How many uploads of blobs run side by side.
const PARALLEL: usize = 8;

/// One change with its file already sealed.
struct Ready {
    file: Id,
    change: Change,
    blob: Option<[u8; 32]>,
}

/// The blobs of one upload, each with where its change is in the changes made ready.
type Batch = Vec<(usize, Vec<u8>)>;

/// What every entry of this push is made with.
struct Writer<'a> {
    state: &'a State,
    relay: &'a Relay<'a>,
    keys: &'a Keys,
    identity: IdentityKey,
    device: brain_seal::Id,
    head: Head,
}

pub(super) fn push(
    state: &State,
    relay: &Relay<'_>,
    keys: &Keys,
    changes: &[Local],
) -> Result<Pushed, SyncError> {
    let log = relay.log;
    // Nothing is written onto a log never read: the caller pulls first.
    let head = state.high_water(log).map_err(store)?;
    let head = head.ok_or(SyncError::Conflict)?;
    let held = state.control(log).map_err(store)?;
    let held: Vec<&Entry> = held.iter().collect();
    let team = if log == keys.org {
        None
    } else {
        super::pull::team(state, keys)?
    };
    let anchor = match &team {
        Some(team) => brain_seal::Anchor::Team(team),
        None => brain_seal::Anchor::Pinned(keys.genesis),
    };
    let mut replay =
        Replay::new(&held, &keys.seed, keys.org, anchor)?.ok_or(SyncError::Conflict)?;
    for entry in &held {
        replay.step(entry);
    }
    let device = match &replay.roster {
        Some(Roster::Team(team)) => keys.device_in_team(team),
        Some(Roster::Folder(folder)) => keys.device_in_folder(folder),
        None => return Err(SyncError::Conflict),
    };
    let mut writer = Writer {
        state,
        relay,
        keys,
        identity: keys.seed.identity(keys.org.0),
        device: device.ok_or(SyncError::Removed)?,
        head,
    };
    if replay.is_admin(keys) {
        writer.catch_up(&mut replay)?;
    }
    if changes.is_empty() {
        return Ok(nothing());
    }
    let epoch = replay.epoch().ok_or(SyncError::Conflict)?;
    let key = replay.key(epoch).ok_or(SyncError::Conflict)?;
    let mut pushed = nothing();
    let ready = writer.upload(key, epoch, changes, &mut pushed.left_out)?;
    writer.commit(key, epoch, &ready, &mut pushed)?;
    Ok(pushed)
}

/// A push that has made no entry and left nothing out.
fn nothing() -> Pushed {
    Pushed {
        seqs: Vec::new(),
        left_out: Vec::new(),
    }
}

/// The act a local change is, and the body it seals. A delete or a move of a file never synced
/// says nothing to anyone.
fn act(local: &Local, blob: Option<[u8; 32]>) -> Option<Act> {
    let file = local.file.0;
    match (blob, local.base) {
        (Some(blob), base) => Some(Act::Put {
            file,
            base,
            blob,
            path: local.path.clone(),
        }),
        (None, Some(base)) if local.moved => Some(Act::Move {
            file,
            base,
            path: local.path.clone(),
        }),
        (None, Some(base)) => Some(Act::Delete { file, base }),
        (None, None) => None,
    }
}

/// Uploads each batch on its own thread and returns the changes whose blob was too large.
fn side_by_side(relay: &Relay<'_>, wave: Vec<Batch>) -> Result<Vec<usize>, SyncError> {
    std::thread::scope(|scope| {
        let running: Vec<_> = wave
            .into_iter()
            .map(|batch| scope.spawn(move || put(relay, batch)))
            .collect();
        let mut refused = Vec::new();
        for upload in running {
            refused.extend(upload.join().expect("an upload does not panic")?);
        }
        Ok(refused)
    })
}

/// Uploads one batch, halving it where the relay finds it too large.
fn put(relay: &Relay<'_>, batch: Batch) -> Result<Vec<usize>, SyncError> {
    let (at, blobs): (Vec<usize>, Vec<Vec<u8>>) = batch.into_iter().unzip();
    let body = Blobs { blobs };
    match relay.post::<Stored>("b", &body) {
        Ok(_) => Ok(Vec::new()),
        Err(SyncError::Refused(413)) if at.len() == 1 => Ok(at),
        Err(SyncError::Refused(413)) => {
            let mut left: Batch = at.into_iter().zip(body.blobs).collect();
            let right = left.split_off(left.len() / 2);
            let mut refused = put(relay, left)?;
            refused.extend(put(relay, right)?);
            Ok(refused)
        }
        Err(error) => Err(error),
    }
}

impl Writer<'_> {
    /// An entry at the end of the log, its payload sealed by `seal` once its header is known.
    fn entry(
        &self,
        epoch: u32,
        blobs: Vec<[u8; 32]>,
        seal: impl FnOnce(&Entry) -> Payload,
    ) -> Entry {
        let mut entry = Entry {
            suite: SUITE,
            org: self.keys.org,
            log: self.relay.log,
            seq: self.head.seq + 1,
            prev: self.head.hash,
            epoch,
            author: self.relay.access.key.verifying_key().to_bytes(),
            blobs,
            payload: Vec::new(),
            signature: [0; 64],
        };
        entry.payload = seal(&entry).to_bytes();
        entry.sign(&self.relay.access.key);
        entry
    }

    fn send(&mut self, entries: Vec<Entry>) -> Result<(), SyncError> {
        let last = entries.last().map(|e| Head {
            seq: e.seq,
            hash: e.hash(),
        });
        let commit = Commit {
            entries,
            access: None,
        };
        self.relay.tell("entries", &commit)?;
        if let Some(head) = last {
            self.state
                .raise_high_water(self.relay.log, head)
                .map_err(store)?;
            self.head = head;
        }
        Ok(())
    }

    /// Writes one `NewEpoch` at the relay's epoch where it is past the log's, however far.
    fn catch_up(&mut self, replay: &mut Replay<'_>) -> Result<(), SyncError> {
        let listed: AccessState = self.relay.get("access")?;
        let Some(ours) = replay.epoch().filter(|ours| listed.epoch > *ours) else {
            return Ok(());
        };
        let old = replay.key(ours).ok_or(SyncError::Conflict)?;
        let new = EpochKey::random();
        let (org, log, epoch) = (self.keys.org, self.relay.log, listed.epoch);
        let clear = Clear::new(
            org.0,
            log.0,
            epoch,
            &new,
            Some((ours, old)),
            &replay.recipients(),
        )
        .map_err(|_| SyncError::Conflict)?;
        let op = if log == org {
            Op::Team(TeamOp::NewEpoch { epoch })
        } else {
            Op::Folder(FolderOp::NewEpoch { epoch })
        };
        let entry = self.entry(epoch, Vec::new(), |entry| {
            let signed = SignedOp::new(op, self.device, &self.identity, &position(entry), &clear);
            let plain = Sealed::Op(signed).to_bytes();
            Payload {
                sealed: seal_payload(&new, &entry.header_bytes(), &plain),
                clear,
            }
        });
        self.send(vec![entry.clone()])?;
        replay.began(epoch, new);
        replay.step(&entry);
        if !self.state.put_control(&entry).map_err(store)? {
            return Err(SyncError::Forked);
        }
        Ok(())
    }

    /// Seals each body and uploads the blobs, as many to a request as it holds and `PARALLEL`
    /// requests side by side. The changes keep their order. A blob the relay finds too large on
    /// its own leaves its file out.
    fn upload(
        &self,
        key: &EpochKey,
        epoch: u32,
        changes: &[Local],
        left_out: &mut Vec<Id>,
    ) -> Result<Vec<Ready>, SyncError> {
        let mut ready: Vec<Ready> = Vec::new();
        let mut wave: Vec<Batch> = Vec::new();
        let mut batch: Batch = Vec::new();
        let mut size = 0;
        let mut refused: Vec<usize> = Vec::new();
        for local in changes {
            let sealed = local.body.as_ref().map(|body| {
                let ctx = FileCtx {
                    org: self.keys.org.0,
                    log: self.relay.log.0,
                    epoch,
                    file_id: local.file.0,
                };
                seal_file(key, &ctx, body)
            });
            let blob = sealed.as_ref().map(|s| Sha256::digest(s).into());
            let Some(act) = act(local, blob) else {
                continue;
            };
            if let Some(sealed) = sealed {
                if batch.len() == MOST_BLOBS || size + sealed.len() > MOST_BLOB_BYTES {
                    wave.extend((!batch.is_empty()).then(|| std::mem::take(&mut batch)));
                    size = 0;
                    if wave.len() == PARALLEL {
                        refused.extend(side_by_side(self.relay, std::mem::take(&mut wave))?);
                    }
                }
                size += sealed.len();
                batch.push((ready.len(), sealed));
            }
            ready.push(Ready {
                file: local.file,
                change: Change {
                    actor: local.actor,
                    act,
                },
                blob,
            });
        }
        wave.extend((!batch.is_empty()).then_some(batch));
        refused.extend(side_by_side(self.relay, wave)?);
        refused.sort_unstable();
        left_out.extend(refused.iter().map(|at| ready[*at].file));
        let mut at = 0;
        ready.retain(|_| {
            at += 1;
            refused.binary_search(&(at - 1)).is_err()
        });
        Ok(ready)
    }

    fn changes_entry(&self, key: &EpochKey, epoch: u32, chunk: &[Ready]) -> Entry {
        let blobs = chunk.iter().filter_map(|r| r.blob).collect();
        self.entry(epoch, blobs, |entry| {
            let changes = Changes {
                device: self.device,
                at_ms: now_ms(),
                changes: chunk.iter().map(|r| r.change.clone()).collect(),
            };
            let clear = Clear::default();
            let signed = SignedChanges::new(changes, &self.identity, &position(entry), &clear);
            let plain = Sealed::Changes(signed).to_bytes();
            Payload {
                sealed: seal_payload(key, &entry.header_bytes(), &plain),
                clear,
            }
        })
    }

    /// Commits `ready` in entries of up to `MOST_CHANGES`, as many entries to a commit as it
    /// holds. What the relay finds too large is halved, and one change too large on its own is
    /// left out.
    fn commit(
        &mut self,
        key: &EpochKey,
        epoch: u32,
        ready: &[Ready],
        pushed: &mut Pushed,
    ) -> Result<(), SyncError> {
        let start = self.head;
        let mut entries: Vec<Entry> = Vec::new();
        let mut size = 0;
        let mut taken = 0;
        for chunk in ready.chunks(MOST_CHANGES) {
            let entry = self.changes_entry(key, epoch, chunk);
            let bytes = entry.to_bytes().len();
            // Room for the commit's own count and flag.
            if !entries.is_empty() && size + bytes + 64 > MOST_BLOB_BYTES {
                break;
            }
            if bytes > MOST_ENTRY_BYTES && chunk.len() > 1 {
                break;
            }
            self.head = Head {
                seq: entry.seq,
                hash: entry.hash(),
            };
            size += bytes;
            taken += chunk.len();
            entries.push(entry);
        }
        // Each entry was chained onto the one before; the head moves for good once it is taken.
        self.head = start;
        let seqs: Vec<u64> = entries.iter().map(|e| e.seq).collect();
        let sent = if entries.is_empty() {
            Err(SyncError::Refused(413))
        } else {
            self.send(entries)
        };
        match sent {
            Ok(()) => pushed.seqs.extend(seqs),
            Err(SyncError::Refused(413)) if ready.len() == 1 => {
                pushed.left_out.push(ready[0].file);
                return Ok(());
            }
            Err(SyncError::Refused(413)) => {
                let (left, right) = ready.split_at(ready.len() / 2);
                self.commit(key, epoch, left, pushed)?;
                return self.commit(key, epoch, right, pushed);
            }
            Err(error) => return Err(error),
        }
        if taken < ready.len() {
            self.commit(key, epoch, &ready[taken..], pushed)?;
        }
        Ok(())
    }
}
