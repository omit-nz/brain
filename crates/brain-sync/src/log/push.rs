//! Writing a log: catch its epoch up, seal each file, upload the blobs, then commit the changes and
//! record what each accepted commit made.

use std::cmp::Reverse;

use brain_seal::{
    Act, Canonical, Change, Changes, Clear, EpochKey, FileCtx, FolderOp, Held, IdentityKey,
    Listing, MOST_CHANGES, MOST_EPOCH, MOST_EPOCHS_AHEAD, Op, Payload, Sealed, SignedChanges,
    SignedOp, Team, TeamOp, seal_file, seal_payload,
};
use brain_wire::{
    AccessState, AccessWrite, Blobs, Commit, Entry, Head, Id, Listed, MOST_BLOB_BYTES, MOST_BLOBS,
    MOST_ENTRY_BYTES, MOST_KEYS, Right, SUITE, Stored, Wire,
};
use sha2::{Digest, Sha256};

use super::read::Chain;
use super::recipients::recipients;
use super::relay::{PARALLEL, Relay, now_ms};
use super::replay::{Replay, Roster, Step, position};
use super::{Local, Make, Pushed, SyncError, store};
use crate::keys::Keys;
use crate::state::{Intent, Origin, State};

/// One change with its file already sealed.
struct Ready<'a> {
    local: &'a Local,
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
    /// What the next entry is chained onto.
    head: Head,
    /// The team as read last, for a folder. None on the team log, and for a partner.
    team: Option<Team>,
}

/// What a push or a control commit does with a log read and found writable.
type Run<'a, T> = dyn FnMut(&mut Writer<'_>, &mut Replay<'_>) -> Result<T, SyncError> + 'a;

/// Reads what is held of the log, and runs `run` where this computer is listed on it and nobody the
/// log lists has written past the highest head seen. What others left there is read and refused by
/// every computer, and the next entry is chained onto it, or one such entry would stop the log.
/// It is not kept: the high water moves once an entry of this computer's stands on it. Where it
/// fills a batch nothing is written, since a reader stops at a batch that no member signed in.
fn on_log<T>(
    state: &State,
    relay: &Relay<'_>,
    keys: &Keys,
    run: &mut Run<'_, T>,
) -> Result<T, SyncError> {
    let log = relay.log;
    // Nothing is written onto a log never read: the caller pulls first.
    let high = state.high_water(log).map_err(store)?;
    let high = high.ok_or(SyncError::Conflict)?;
    let held = state.control(log).map_err(store)?;
    let held: Vec<&Entry> = held.iter().collect();
    let team = if log == keys.org {
        None
    } else {
        super::pull::team(state, keys)?
    };
    // A team computer that has not read the team log cannot judge a folder yet.
    let first = held.first().map(|entry| entry.hash());
    if log != keys.org && team.is_none() && first != Some(keys.genesis) {
        return Err(SyncError::Conflict);
    }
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
    if !replay.lists(keys) {
        return Err(SyncError::Removed);
    }
    let mut chain = Chain::new(relay, high.seq, Some(high));
    let (tail, _) = chain.batch(relay)?;
    for entry in &tail {
        replay.step(entry);
    }
    let theirs = replay.vouched.is_some_and(|last| last.seq > high.seq);
    if theirs || relay.most.is_full(tail.len(), chain.bytes()) {
        return Err(SyncError::Conflict);
    }
    let mut writer = Writer {
        state,
        relay,
        keys,
        identity: keys.seed.identity(keys.org.0),
        device: device.ok_or(SyncError::Removed)?,
        head: chain.head().unwrap_or(high),
        team: team.clone(),
    };
    run(&mut writer, &mut replay)
}

pub(super) fn push(
    state: &State,
    relay: &Relay<'_>,
    keys: &Keys,
    changes: &[Local],
    may_go: &dyn Fn(Id) -> bool,
) -> Result<Pushed, SyncError> {
    on_log(state, relay, keys, &mut |writer, replay| {
        nothing_unread(state, relay)?;
        let mut pushed = nothing();
        if replay.is_admin(keys) {
            pushed.seqs.extend(writer.catch_up(replay)?);
        }
        if changes.is_empty() {
            return Ok(pushed);
        }
        writer.read_team()?;
        // Until an owner's computer begins an epoch without it, or takes it off the folder.
        if replay.key_is_out(writer.team.as_ref()) {
            return Err(SyncError::Conflict);
        }
        let epoch = replay.epoch().ok_or(SyncError::Conflict)?;
        let key = replay.key(epoch).ok_or(SyncError::Conflict)?;
        let ready = writer.upload(key, epoch, changes, &mut pushed.left_out)?;
        writer.commit(key, epoch, ready, may_go, &mut pushed)?;
        Ok(pushed)
    })
}

/// Appends the control operations `make` names and the access list the log's state then leaves, in
/// one commit, or sends nothing where it names none and the relay holds that list already. `make`
/// sees the state the first is made on, and says what each is. `rotate`, for a
/// removal, ends the same commit with a `NewEpoch` and raises the relay's epoch with it, so no
/// computer it removes is given a later key or left listed. Any other commit starts with one where
/// a computer already gone holds the key, so nothing more is sealed to that.
pub(super) fn control(
    state: &State,
    relay: &Relay<'_>,
    keys: &Keys,
    rotate: bool,
    make: &Make<'_>,
) -> Result<(), SyncError> {
    on_log(state, relay, keys, &mut |writer, replay| {
        if !replay.is_admin(keys) {
            return Err(SyncError::Refused(403));
        }
        writer.catch_up(replay)?;
        let ops = make(replay.roster.as_ref().ok_or(SyncError::Conflict)?)?;
        let ours = replay.epoch().ok_or(SyncError::Conflict)?;
        let listed: AccessState = relay.get("access")?;
        if listed.epoch != ours {
            return Err(SyncError::Conflict);
        }
        let start = writer.head;
        let mut entries = Vec::new();
        // The relay takes a raise of one a commit, and no more.
        let next = ours.checked_add(1).ok_or(SyncError::Refused(400))?;
        let mut epoch = ours;
        if !rotate && replay.left_in_epoch() {
            epoch = next;
            entries.push(writer.new_epoch(replay, epoch)?);
        }
        for op in ops {
            entries.push(writer.operation(replay, epoch, op)?);
        }
        if rotate {
            epoch = next;
            entries.push(writer.new_epoch(replay, epoch)?);
        }
        // Each entry was chained onto the one before; the head moves for good once they are taken.
        writer.head = start;
        let held = state.control(relay.log).map_err(store)?;
        let roster = replay.roster.as_ref().ok_or(SyncError::Conflict)?;
        let keys = access(roster, &held, &entries)?;
        // The relay gives its list in no order. No key is in either twice.
        let same = keys.len() == listed.keys.len() && keys.iter().all(|k| listed.keys.contains(k));
        if entries.is_empty() && same {
            return Ok(());
        }
        let write = AccessWrite {
            replaces: listed.version,
            epoch,
            keys,
        };
        writer.send(entries, true, Some(write))
    })
}

/// The list the relay is to hold for `roster`, with the hash of the last entry each removed key
/// reads.
fn access(roster: &Roster, held: &[Entry], new: &[Entry]) -> Result<Vec<Listed>, SyncError> {
    let list = match roster {
        Roster::Team(team) => team.access_list(),
        Roster::Folder(folder) => folder.access_list(),
    };
    listed(newest(list), |seq| {
        let last = held.iter().chain(new).find(|e| e.seq == seq);
        last.map(Entry::hash)
    })
}

/// `list` without the computers removed longest ago, where it is more than the relay holds. One left
/// out is shut out all the same, by the relay for a key it does not list. One removed from this
/// folder alone is then not told so, and not led to delete its copy.
fn newest(mut list: Vec<Listing>) -> Vec<Listing> {
    list.sort_by_key(|listing| match listing.right {
        Held::Removed { until_seq } => Reverse(until_seq),
        _ => Reverse(u64::MAX),
    });
    list.truncate(MOST_KEYS);
    list
}

/// `list` as the relay holds it. `hash_at` gives the hash of the entry at a sequence.
pub(crate) fn listed(
    list: Vec<Listing>,
    hash_at: impl Fn(u64) -> Option<[u8; 32]>,
) -> Result<Vec<Listed>, SyncError> {
    list.into_iter()
        .map(|listing| {
            let right = match listing.right {
                Held::Read => Right::Read,
                Held::Write => Right::Write,
                Held::Admin => Right::Admin,
                Held::Recover => Right::Recover,
                Held::Removed { until_seq } => Right::Removed {
                    until_seq,
                    hash: hash_at(until_seq).ok_or(SyncError::Conflict)?,
                },
            };
            Ok(Listed {
                key: listing.key,
                right,
                not_after: listing.not_after,
            })
        })
        .collect()
}

/// The changes are made on the head, so nothing another computer wrote may be unapplied before
/// it: `Conflict` sends the caller to pull and apply first. This computer's own entries past the
/// cursor pass only where it recorded them: one it died before recording is unread like any other.
fn nothing_unread(state: &State, relay: &Relay<'_>) -> Result<(), SyncError> {
    let cursor = state.cursor(relay.log).map_err(store)?;
    let high = state.high_water(relay.log).map_err(store)?;
    let Some(high) = high.filter(|high| cursor < high.seq) else {
        return Ok(());
    };
    let (unread, _) = Chain::new(relay, cursor, Some(high)).batch(relay)?;
    let own = relay.access.key.verifying_key().to_bytes();
    let sent = state.sent(relay.log).map_err(store)?;
    let reached = unread.last().is_some_and(|entry| entry.seq >= high.seq);
    // What follows the high water nobody of the log signed, or `on_log` had stopped at it.
    let mut held = unread.iter().take_while(|entry| entry.seq <= high.seq);
    if !reached || held.any(|entry| entry.author != own || entry.seq > sent) {
        return Err(SyncError::Conflict);
    }
    Ok(())
}

/// A push that has made no entry and left nothing out.
fn nothing() -> Pushed {
    Pushed {
        seqs: Vec::new(),
        left_out: Vec::new(),
        held_back: Vec::new(),
    }
}

/// Takes out of the `MOST_CHANGES` of `ready` that start at `from` each put that may no longer go,
/// and names its file in `held_back`. A move cannot be taken out alone, as a later change may take
/// the name it leaves: it is `Conflict`, so the caller reads the folder afresh. A delete says no
/// text, so it is not asked.
fn ask(
    ready: &mut Vec<Ready<'_>>,
    from: usize,
    may_go: &dyn Fn(Id) -> bool,
    held_back: &mut Vec<Id>,
) -> Result<(), SyncError> {
    let mut at = from;
    while at < ready.len() && at < from + MOST_CHANGES {
        let Ready { local, change, .. } = &ready[at];
        if matches!(change.act, Act::Delete { .. }) || may_go(local.file) {
            at += 1;
        } else if local.moved {
            return Err(SyncError::Conflict);
        } else {
            held_back.push(local.file);
            ready.remove(at);
        }
    }
    Ok(())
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

    /// Commits `entries`. Where they are `control` entries each is kept before the high water
    /// passes it, so a death between the two never leaves a head whose key change is not held.
    fn send(
        &mut self,
        entries: Vec<Entry>,
        control: bool,
        access: Option<AccessWrite>,
    ) -> Result<(), SyncError> {
        let last = entries.last().map(|e| Head {
            seq: e.seq,
            hash: e.hash(),
        });
        let commit = Commit { entries, access };
        self.relay.tell("entries", &commit)?;
        for entry in commit.entries.iter().filter(|_| control) {
            if !self.state.put_control(entry).map_err(store)? {
                return Err(SyncError::Forked);
            }
        }
        if let Some(head) = last {
            self.state
                .raise_high_water(self.relay.log, head)
                .map_err(store)?;
            self.head = head;
            // A control entry leaves no file to record.
            if control {
                self.state
                    .set_sent(self.relay.log, head.seq)
                    .map_err(store)?;
            }
        }
        Ok(())
    }

    /// Writes one `NewEpoch` at the relay's epoch where it is past the log's, and returns its
    /// sequence.
    fn catch_up(&mut self, replay: &mut Replay<'_>) -> Result<Option<u64>, SyncError> {
        let listed: AccessState = self.relay.get("access")?;
        let Some(ours) = replay.epoch().filter(|ours| listed.epoch > *ours) else {
            return Ok(None);
        };
        if listed.epoch > MOST_EPOCH && listed.epoch - ours > MOST_EPOCHS_AHEAD {
            return Err(SyncError::Refused(400));
        }
        let entry = self.new_epoch(replay, listed.epoch)?;
        let seq = entry.seq;
        self.send(vec![entry], true, None)?;
        Ok(Some(seq))
    }

    /// Reads who the team has let go since its log was last pulled here, so that nothing is
    /// sealed with a key one of them holds. None to read on the team log, or for a partner.
    fn read_team(&mut self) -> Result<(), SyncError> {
        if self.team.is_none() {
            return Ok(());
        }
        let org = self.keys.org;
        let Relay {
            transport, access, ..
        } = *self.relay;
        match super::pull_control(self.state, transport, access, org, self.keys) {
            // The caller's own reading of the team log says what a removal means.
            Err(SyncError::Removed) => return Err(SyncError::Conflict),
            read => read?,
        };
        self.team = super::pull::team(self.state, self.keys)?;
        Ok(())
    }

    /// The next entry of a commit, `op` under `epoch`.
    fn operation(
        &mut self,
        replay: &mut Replay<'_>,
        epoch: u32,
        op: Op,
    ) -> Result<Entry, SyncError> {
        let key = replay.key(epoch).ok_or(SyncError::Conflict)?;
        let (org, log) = (self.keys.org, self.relay.log);
        let to = recipients(&op, replay.roster.as_ref(), self.team.as_ref())?;
        let clear =
            Clear::new(org.0, log.0, epoch, key, None, &to).map_err(|_| SyncError::Refused(400))?;
        let entry = self.signed(epoch, key, op, clear);
        self.follow(replay, &entry, SyncError::Refused(403))?;
        Ok(entry)
    }

    /// The next entry of a commit, a `NewEpoch`.
    fn new_epoch(&mut self, replay: &mut Replay<'_>, epoch: u32) -> Result<Entry, SyncError> {
        let ours = replay.epoch().ok_or(SyncError::Conflict)?;
        let old = replay.key(ours).ok_or(SyncError::Conflict)?;
        let new = EpochKey::random();
        let (org, log) = (self.keys.org, self.relay.log);
        let op = if log == org {
            Op::Team(TeamOp::NewEpoch { epoch })
        } else {
            Op::Folder(FolderOp::NewEpoch { epoch })
        };
        self.read_team()?;
        let to = recipients(&op, replay.roster.as_ref(), self.team.as_ref())?;
        let clear = Clear::new(org.0, log.0, epoch, &new, Some((ours, old)), &to)
            .map_err(|_| SyncError::Conflict)?;
        let entry = self.signed(epoch, &new, op, clear);
        replay.began(epoch, new);
        self.follow(replay, &entry, SyncError::Conflict)?;
        Ok(entry)
    }

    /// A control entry at the end of the log, `op` signed by this computer and sealed by `key`.
    fn signed(&self, epoch: u32, key: &EpochKey, op: Op, clear: Clear) -> Entry {
        self.entry(epoch, Vec::new(), |entry| {
            let signed = SignedOp::new(op, self.device, &self.identity, &position(entry), &clear);
            let plain = Sealed::Op(signed).to_bytes();
            Payload {
                sealed: seal_payload(key, &entry.header_bytes(), &plain),
                clear,
            }
        })
    }

    /// Judges `entry` as every reader will, before it is in the log for good, and puts the next
    /// one after it. One no reader would take is `refused`.
    fn follow(
        &mut self,
        replay: &mut Replay<'_>,
        entry: &Entry,
        refused: SyncError,
    ) -> Result<(), SyncError> {
        if !matches!(replay.step(entry), Step::Control) {
            return Err(refused);
        }
        self.head = Head {
            seq: entry.seq,
            hash: entry.hash(),
        };
        Ok(())
    }

    /// Seals each body and uploads the blobs, as many to a request as it holds and `PARALLEL`
    /// requests side by side. The changes keep their order. A blob the relay finds too large on
    /// its own leaves its file out.
    fn upload<'c>(
        &self,
        key: &EpochKey,
        epoch: u32,
        changes: &'c [Local],
        left_out: &mut Vec<Id>,
    ) -> Result<Vec<Ready<'c>>, SyncError> {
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
                local,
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
        left_out.extend(refused.iter().map(|at| ready[*at].local.file));
        let mut at = 0;
        ready.retain(|_| {
            at += 1;
            refused.binary_search(&(at - 1)).is_err()
        });
        Ok(ready)
    }

    fn changes_entry(&self, key: &EpochKey, epoch: u32, chunk: &[Ready<'_>]) -> Entry {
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
    /// left out. `may_go` is asked of the changes of each entry right before it is made.
    fn commit(
        &mut self,
        key: &EpochKey,
        epoch: u32,
        mut ready: Vec<Ready<'_>>,
        may_go: &dyn Fn(Id) -> bool,
        pushed: &mut Pushed,
    ) -> Result<(), SyncError> {
        let start = self.head;
        let mut entries: Vec<Entry> = Vec::new();
        let mut size = 0;
        let mut taken = 0;
        loop {
            ask(&mut ready, taken, may_go, &mut pushed.held_back)?;
            let chunk = &ready[taken..ready.len().min(taken + MOST_CHANGES)];
            if chunk.is_empty() {
                break;
            }
            let entry = self.changes_entry(key, epoch, chunk);
            let bytes = entry.to_bytes().len();
            // Room for the commit's own count and flag.
            if !entries.is_empty() && size + bytes + 64 > MOST_BLOB_BYTES {
                break;
            }
            // A single change too large goes alone, for the relay to refuse.
            if bytes > MOST_ENTRY_BYTES && (!entries.is_empty() || chunk.len() > 1) {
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
        if ready.is_empty() {
            return Ok(());
        }
        let seqs: Vec<u64> = entries.iter().map(|e| e.seq).collect();
        let sent = if entries.is_empty() {
            Err(SyncError::Refused(413))
        } else {
            self.mark_edited(&ready[..taken])?;
            self.send(entries, false, None)
        };
        match sent {
            Ok(()) => {
                self.record(&ready[..taken], &seqs)?;
                self.state
                    .set_sent(self.relay.log, self.head.seq)
                    .map_err(store)?;
                pushed.seqs.extend(seqs);
            }
            Err(SyncError::Refused(413)) if ready.len() == 1 => {
                pushed.left_out.push(ready[0].local.file);
                return Ok(());
            }
            Err(SyncError::Refused(413)) => {
                let right = ready.split_off(ready.len() / 2);
                self.commit(key, epoch, ready, may_go, pushed)?;
                return self.commit(key, epoch, right, may_go, pushed);
            }
            Err(error) => return Err(error),
        }
        if taken < ready.len() {
            self.commit(key, epoch, ready.split_off(taken), may_go, pushed)?;
        }
        Ok(())
    }

    /// A received note about to be sent with a new body is this computer's work too. Marked
    /// before the commit, so a death once the relay has it leaves no note for a wipe to delete.
    fn mark_edited(&self, taken: &[Ready<'_>]) -> Result<(), SyncError> {
        let log = self.relay.log;
        for Ready { local, change, .. } in taken {
            if !matches!(change.act, Act::Put { .. } | Act::Probe { .. }) {
                continue;
            }
            let (Some(row), Some(body)) = (
                self.state.file(log, local.file).map_err(store)?,
                &local.body,
            ) else {
                continue;
            };
            if row.body_hash != <[u8; 32]>::from(Sha256::digest(body)) {
                self.state.mark_edited(log, local.file).map_err(store)?;
            }
        }
        Ok(())
    }

    /// What a commit the relay accepted made of each file, so the next pass sends none of it
    /// again. `replaces_hash` is the body's own, so a death between the two calls still settles on
    /// the next pull.
    fn record(&self, taken: &[Ready<'_>], seqs: &[u64]) -> Result<(), SyncError> {
        let log = self.relay.log;
        let mut rows = Vec::new();
        for (chunk, &version) in taken.chunks(MOST_CHANGES).zip(seqs) {
            for Ready { local, change, .. } in chunk {
                let held = self.state.file(log, local.file).map_err(store)?;
                let origin = held.as_ref().map_or(Origin::Local, |row| row.origin);
                let body = match change.act {
                    Act::Put { .. } | Act::Probe { .. } => local.body.clone(),
                    Act::Move { .. } => held.as_ref().and_then(|row| row.body.clone()),
                    Act::Delete { .. } => {
                        self.state.forget_file(log, local.file).map_err(store)?;
                        continue;
                    }
                };
                // A move of a file whose merge base was cleared keeps the hash of its row.
                let hash = match &body {
                    Some(body) => Sha256::digest(body).into(),
                    None => match &held {
                        Some(row) => row.body_hash,
                        None => continue,
                    },
                };
                rows.push(Intent {
                    file: local.file,
                    path: local.path.clone(),
                    version,
                    body_hash: hash,
                    replaces_hash: Some(hash),
                    body,
                    origin,
                });
            }
        }
        let files: Vec<Id> = rows.iter().map(|row| row.file).collect();
        // What was sent takes nothing from the log: a note moved while behind it still is.
        self.state.rerecord(log, &rows).map_err(store)?;
        self.state.written(log, &files, None).map_err(store)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_past_what_the_relay_holds_leaves_out_who_was_removed_longest_ago() {
        let listing = |n: usize, right| Listing {
            key: std::array::from_fn(|at| n.to_be_bytes().get(at).copied().unwrap_or(0)),
            right,
            not_after: None,
        };
        // The last entry's removals come first, and the ones still listed last.
        let removed = (1..=MOST_KEYS).rev().map(|n| {
            let until_seq = u64::try_from(n).unwrap();
            listing(n, Held::Removed { until_seq })
        });
        let live = [Held::Admin, Held::Read, Held::Recover];
        let live = (MOST_KEYS + 1..)
            .zip(live)
            .map(|(n, right)| listing(n, right));
        let live: Vec<_> = live.collect();
        let kept = newest(removed.chain(live.clone()).collect());
        assert_eq!(kept.len(), MOST_KEYS);
        assert_eq!(kept[..3], live[..]);
        let right = |until_seq| Held::Removed { until_seq };
        assert_eq!(kept[3].right, right(u64::try_from(MOST_KEYS).unwrap()));
        assert_eq!(kept[MOST_KEYS - 1].right, right(4));
    }
}
