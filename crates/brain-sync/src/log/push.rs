//! Writing a log: catch its epoch up, seal each file, upload the blobs, then commit the changes.

use brain_seal::{
    Act, Canonical, Change, Changes, Clear, EpochKey, FileCtx, FolderOp, IdentityKey, MOST_CHANGES,
    Op, Payload, Sealed, SignedChanges, SignedOp, TeamOp, seal_file, seal_payload,
};
use brain_wire::{
    AccessState, Blobs, Commit, Entry, Head, MOST_BLOB_BYTES, MOST_BLOBS, MOST_ENTRY_BYTES, SUITE,
    Stored, Wire,
};
use sha2::{Digest, Sha256};

use super::relay::{Relay, now_ms};
use super::replay::{Replay, Roster, position};
use super::{Local, SyncError, store};
use crate::keys::Keys;
use crate::state::State;

/// One change with its file already sealed.
struct Ready {
    change: Change,
    blob: Option<[u8; 32]>,
}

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
) -> Result<Vec<u64>, SyncError> {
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
        return Ok(Vec::new());
    }
    let epoch = replay.epoch().ok_or(SyncError::Conflict)?;
    let key = replay.key(epoch).ok_or(SyncError::Conflict)?;
    let ready = writer.upload(key, epoch, changes)?;
    let mut made = Vec::new();
    writer.commit(key, epoch, &ready, &mut made)?;
    Ok(made)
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

    /// Seals each body and uploads the blobs, as many to a request as it holds. A blob the relay
    /// finds too large on its own leaves its file out.
    fn upload(
        &self,
        key: &EpochKey,
        epoch: u32,
        changes: &[Local],
    ) -> Result<Vec<Ready>, SyncError> {
        let mut ready = Vec::new();
        let mut batch: Vec<(Vec<u8>, Ready)> = Vec::new();
        let mut size = 0;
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
            let change = Change {
                actor: local.actor,
                act,
            };
            let next = Ready { change, blob };
            let Some(sealed) = sealed else {
                ready.push(next);
                continue;
            };
            if batch.len() == MOST_BLOBS || size + sealed.len() > MOST_BLOB_BYTES {
                self.put(std::mem::take(&mut batch), &mut ready)?;
                size = 0;
            }
            size += sealed.len();
            batch.push((sealed, next));
        }
        self.put(batch, &mut ready)?;
        Ok(ready)
    }

    fn put(&self, batch: Vec<(Vec<u8>, Ready)>, ready: &mut Vec<Ready>) -> Result<(), SyncError> {
        if batch.is_empty() {
            return Ok(());
        }
        let (blobs, mut changes): (Vec<_>, Vec<_>) = batch.into_iter().unzip();
        let mut body = Blobs { blobs };
        match self.relay.post::<Stored>("b", &body) {
            Ok(_) => {
                ready.append(&mut changes);
                Ok(())
            }
            Err(SyncError::Refused(413)) if changes.len() == 1 => Ok(()),
            Err(SyncError::Refused(413)) => {
                let half = changes.len() / 2;
                let rest = body.blobs.split_off(half);
                let other = changes.split_off(half);
                self.put(body.blobs.into_iter().zip(changes).collect(), ready)?;
                self.put(rest.into_iter().zip(other).collect(), ready)
            }
            Err(error) => Err(error),
        }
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
        made: &mut Vec<u64>,
    ) -> Result<(), SyncError> {
        let start = self.head;
        let mut entries: Vec<Entry> = Vec::new();
        let mut size = 0;
        let mut from = 0;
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
            Ok(()) => {
                made.extend(seqs);
                from += taken;
            }
            Err(SyncError::Refused(413)) if ready.len() == 1 => return Ok(()),
            Err(SyncError::Refused(413)) => {
                let (left, right) = ready.split_at(ready.len() / 2);
                self.commit(key, epoch, left, made)?;
                return self.commit(key, epoch, right, made);
            }
            Err(error) => return Err(error),
        }
        if from < ready.len() {
            self.commit(key, epoch, &ready[from..], made)?;
        }
        Ok(())
    }
}
