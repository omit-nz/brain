//! Writing a log: catch its epoch up, seal each file, upload the blobs, then commit the changes and
//! record what each accepted commit made.

use std::cmp::Reverse;

use brain_seal::{
    Act, Canonical, Change, Changes, Clear, EpochKey, FileCtx, FolderOp, Held, IdentityKey,
    Listing, MOST_CHANGES, Op, Payload, Proposable, Sealed, SignedChanges, SignedOp, Team, TeamOp,
    seal_file, seal_payload,
};
use brain_wire::{
    AccessState, AccessWrite, Blobs, Commit, Entry, Head, Id, Listed, MOST_BLOB_BYTES, MOST_BLOBS,
    MOST_ENTRY_BYTES, Right, SUITE, Stored, Wire,
};
use sha2::{Digest, Sha256};

use super::read::Pages;
use super::recipients::recipients;
use super::relay::{PARALLEL, Relay, now_ms};
use super::replay::{Replay, Roster, Step, position};
use super::{Local, Make, Pushed, SyncError, store};
use crate::keys::Keys;
use crate::state::{Intent, Origin, State};

/// The highest epoch of the relay's that is followed however far it is past the log's: the relay is
/// not trusted, and an epoch near the last number would leave a log with no key to move to. One
/// raise a write, the most a relay that keeps its rules takes, does not get here.
const MOST_EPOCH: u32 = u32::MAX / 2;

/// How far past the log's an epoch above `MOST_EPOCH` is still followed, so a log that a relay
/// brought there can go on, and does not reach the last number by jumps.
const MOST_EPOCHS_AHEAD: u32 = 64;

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
    /// The recovery kits typed, none for a push.
    kits: &'a [&'a Keys],
    identity: IdentityKey,
    device: brain_seal::Id,
    head: Head,
    /// The team as read last, for a folder. None on the team log, and for a partner.
    team: Option<Team>,
}

/// What a push or a control commit does with a log read and found writable.
type Run<'a, T> = dyn FnMut(&mut Writer<'_>, &mut Replay<'_>) -> Result<T, SyncError> + 'a;

/// Reads what is held of the log, and runs `run` where this computer is listed on it and, where
/// `read_all` says so, nothing of it is unread. A control commit needs only every control entry,
/// which the head it is chained onto holds.
fn on_log<T>(
    state: &State,
    relay: &Relay<'_>,
    keys: &Keys,
    kits: &[&Keys],
    read_all: bool,
    run: &mut Run<'_, T>,
) -> Result<T, SyncError> {
    let log = relay.log;
    // Nothing is written onto a log never read: the caller pulls first.
    let head = state.high_water(log).map_err(store)?;
    let head = head.ok_or(SyncError::Conflict)?;
    let held = state.control(log).map_err(store)?;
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
    let replayed = super::pull::replay(&held, keys, anchor)?;
    let mut replay = replayed.ok_or(SyncError::Conflict)?;
    let device = match &replay.roster {
        Some(Roster::Team(team)) => keys.device_in_team(team),
        Some(Roster::Folder(folder)) => keys.device_in_folder(folder),
        None => return Err(SyncError::Conflict),
    };
    if !replay.lists(keys) {
        return Err(SyncError::Removed);
    }
    if read_all {
        nothing_unread(state, relay, head)?;
    }
    let mut writer = Writer {
        state,
        relay,
        keys,
        kits,
        identity: keys.seed.identity(keys.org.0),
        device: device.ok_or(SyncError::Removed)?,
        head,
        team: team.clone(),
    };
    run(&mut writer, &mut replay)
}

pub(super) fn push(
    state: &State,
    relay: &Relay<'_>,
    keys: &Keys,
    changes: &[Local],
) -> Result<Pushed, SyncError> {
    on_log(state, relay, keys, &[], true, &mut |writer, replay| {
        let mut pushed = nothing();
        if replay.is_admin(keys) {
            pushed.seqs.extend(writer.catch_up(replay)?);
        }
        if changes.is_empty() {
            return Ok(pushed);
        }
        let epoch = replay.epoch().ok_or(SyncError::Conflict)?;
        let key = replay.key(epoch).ok_or(SyncError::Conflict)?;
        let ready = writer.upload(key, epoch, changes, &mut pushed.left_out)?;
        writer.commit(key, epoch, &ready, &mut pushed)?;
        Ok(pushed)
    })
}

/// Appends the control operations `make` names and the access list the log's state then leaves, in
/// one commit. `make` sees the state the first is made on, and says what each is. Where one of
/// them takes a key out, the same commit ends with a `NewEpoch` and raises the relay's epoch with
/// it, so no computer it removes is given a later key or left listed. Where the log moves on under
/// a removal, the keys it takes out are dropped by a list alone, which needs no head: whoever keeps
/// writing cannot hold off their own removal, and the caller makes the commit again.
pub(super) fn control(
    state: &State,
    relay: &Relay<'_>,
    keys: &Keys,
    kits: &[&Keys],
    make: &Make<'_>,
) -> Result<(), SyncError> {
    on_log(state, relay, keys, kits, false, &mut |writer, replay| {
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
        let roster = replay.roster.as_ref().ok_or(SyncError::Conflict)?;
        let rotate = ops.iter().any(takes_out);
        let gone: Vec<[u8; 32]> = ops.iter().filter_map(|op| key_out(roster, op)).collect();
        for op in ops {
            entries.push(writer.operation(replay, ours, op)?);
        }
        let mut epoch = ours;
        if rotate {
            // The relay takes a raise of one a commit, and no more.
            epoch = ours.checked_add(1).ok_or(SyncError::Refused(400))?;
            entries.push(writer.new_epoch(replay, epoch, None)?);
        }
        // Each entry was chained onto the one before; the head moves for good once they are taken.
        writer.head = start;
        let held = state.control(relay.log).map_err(store)?;
        let roster = replay.roster.as_ref().ok_or(SyncError::Conflict)?;
        let write = AccessWrite {
            replaces: listed.version,
            epoch,
            keys: access(roster, &held, &entries)?,
        };
        let sent = writer.send(entries, true, Some(write));
        if sent == Err(SyncError::Conflict) && !gone.is_empty() {
            drop_keys(relay, &gone)?;
        }
        sent
    })
}

/// Whether `op` leaves someone out who holds the log's key.
fn takes_out(op: &Op) -> bool {
    match op {
        Op::Team(TeamOp::Change(change)) => matches!(
            change,
            Proposable::RemoveDevice { .. } | Proposable::ReplaceRecovery { .. }
        ),
        Op::Folder(FolderOp::Revoke { .. }) => true,
        Op::Folder(FolderOp::Grant { member }) => member.right == Held::Recover,
        _ => false,
    }
}

/// The access key of the computer `op` removes.
fn key_out(roster: &Roster, op: &Op) -> Option<[u8; 32]> {
    match (roster, op) {
        (
            Roster::Team(team),
            Op::Team(TeamOp::Change(Proposable::RemoveDevice { device: gone })),
        ) => {
            let computers = team.computers();
            let found = computers.iter().find(|c| c.device.id == *gone);
            found.map(|c| c.device.access)
        }
        (Roster::Folder(folder), Op::Folder(FolderOp::Revoke { device: gone })) => {
            let members = folder.members();
            let found = members.iter().find(|m| m.device == *gone);
            found.map(|m| m.access)
        }
        _ => None,
    }
}

/// The relay's list as it is now less `gone`, written with no entry.
fn drop_keys(relay: &Relay<'_>, gone: &[[u8; 32]]) -> Result<(), SyncError> {
    let mut listed: AccessState = relay.get("access")?;
    let before = listed.keys.len();
    listed.keys.retain(|l| !gone.contains(&l.key));
    if listed.keys.len() == before {
        return Ok(());
    }
    let write = AccessWrite {
        replaces: listed.version,
        epoch: listed.epoch,
        keys: listed.keys,
    };
    let commit = Commit {
        entries: Vec::new(),
        access: Some(write),
    };
    relay.tell("entries", &commit)
}

/// One `NewEpoch` signed by the kit, above every epoch there was. With `void_from` it is for
/// whoever the log listed before that entry, and nothing from there up to it counts any more.
pub(super) fn rotate(
    state: &State,
    relay: &Relay<'_>,
    kit: &Keys,
    void_from: Option<u64>,
) -> Result<(), SyncError> {
    let mut scan = super::pull::scan(state, relay, kit, void_from.unwrap_or(u64::MAX))?;
    let (log, org) = (relay.log, kit.org);
    let team = match log == org {
        true => None,
        false => super::pull::team(state, kit)?,
    };
    let device = match &scan.replay.roster {
        Some(Roster::Team(team)) => kit.device_in_team(team),
        Some(Roster::Folder(folder)) => kit.device_in_folder(folder),
        None => None,
    };
    let mut writer = Writer {
        state,
        relay,
        keys: kit,
        kits: &[],
        identity: kit.seed.identity(org.0),
        device: device.ok_or(SyncError::Removed)?,
        head: scan.head,
        team,
    };
    let listed: AccessState = relay.get("access")?;
    let epoch = listed.epoch.checked_add(1).ok_or(SyncError::Refused(400))?;
    let entry = writer.new_epoch(&mut scan.replay, epoch, void_from)?;
    let roster = scan.replay.roster.as_ref().ok_or(SyncError::Conflict)?;
    let write = AccessWrite {
        replaces: listed.version,
        epoch,
        keys: access(roster, &scan.taken, &[])?,
    };
    let commit = Commit {
        entries: vec![entry],
        access: Some(write),
    };
    // Kept by the pull after it, which reads it as everyone does.
    relay.tell("entries", &commit)
}

/// The kit whose word `op` needs, if it was typed: the one `roster` lists now.
fn kit_for(roster: &Roster, op: &Op, kits: &[&Keys]) -> Option<(brain_seal::Id, IdentityKey)> {
    let (needs, id, access) = match (roster, op) {
        (Roster::Team(team), Op::Team(op)) => {
            (team.needs_kit(op), team.kit().id, team.kit().access)
        }
        (Roster::Folder(folder), Op::Folder(op)) => {
            let members = folder.members();
            let kit = members.iter().find(|m| m.right == Held::Recover)?;
            (folder.needs_kit(op), kit.device, kit.access)
        }
        _ => return None,
    };
    let typed = |kit: &&&Keys| kit.access_key() == access;
    let kit = kits.iter().find(typed).filter(|_| needs)?;
    Some((id, kit.seed.identity(kit.org.0)))
}

/// How many removed keys a list carries, the newest. The relay takes 1600 rows, and an older one
/// was told long ago: left out it reads nothing, and where the team removed it the cut still tells.
const MOST_REMOVED: usize = 1000;

/// `list` with no more than the newest `MOST_REMOVED` of its removed keys.
fn newest_removed(list: Vec<Listing>) -> Vec<Listing> {
    let until = |listing: &Listing| match listing.right {
        Held::Removed { until_seq } => Some(until_seq),
        _ => None,
    };
    let (mut removed, mut list): (Vec<_>, Vec<_>) =
        list.into_iter().partition(|l| until(l).is_some());
    removed.sort_by_key(|listing| Reverse(until(listing)));
    removed.truncate(MOST_REMOVED);
    list.extend(removed);
    list
}

/// The list the relay is to hold for `roster`, with the hash of the last entry each removed key
/// reads.
fn access(roster: &Roster, held: &[Entry], new: &[Entry]) -> Result<Vec<Listed>, SyncError> {
    let list = match roster {
        Roster::Team(team) => team.access_list(),
        Roster::Folder(folder) => folder.access_list(),
    };
    newest_removed(list)
        .into_iter()
        .map(|listing| {
            let right = match listing.right {
                Held::Read => Right::Read,
                Held::Write => Right::Write,
                Held::Admin => Right::Admin,
                Held::Recover => Right::Recover,
                Held::Removed { until_seq } => {
                    let last = held.iter().chain(new).find(|e| e.seq == until_seq);
                    Right::Removed {
                        until_seq,
                        hash: last.ok_or(SyncError::Conflict)?.hash(),
                    }
                }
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
/// cursor are what it has just pushed.
fn nothing_unread(state: &State, relay: &Relay<'_>, head: Head) -> Result<(), SyncError> {
    let cursor = state.cursor(relay.log).map_err(store)?;
    if cursor >= head.seq {
        return Ok(());
    }
    let own = relay.access.key.verifying_key().to_bytes();
    let mut unread = Pages::new(relay, cursor, Some(head));
    while let Some(page) = unread.next()? {
        if page.iter().any(|entry| entry.author != own) {
            return Err(SyncError::Conflict);
        }
    }
    Ok(())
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
        let entry = self.new_epoch(replay, listed.epoch, None)?;
        let seq = entry.seq;
        self.send(vec![entry], true, None)?;
        Ok(Some(seq))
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
        let entry = self.signed(replay, epoch, key, op, clear);
        self.follow(replay, &entry, SyncError::Refused(403))?;
        Ok(entry)
    }

    /// The next entry of a commit, a `NewEpoch`. A save writes one too, and may not have read who
    /// the team let go, so the team log is read first.
    fn new_epoch(
        &mut self,
        replay: &mut Replay<'_>,
        epoch: u32,
        void_from: Option<u64>,
    ) -> Result<Entry, SyncError> {
        let ours = replay.epoch().ok_or(SyncError::Conflict)?;
        let old = replay.key(ours).ok_or(SyncError::Conflict)?;
        let new = EpochKey::random();
        let (org, log) = (self.keys.org, self.relay.log);
        let op = if log == org {
            Op::Team(TeamOp::NewEpoch { epoch, void_from })
        } else {
            Op::Folder(FolderOp::NewEpoch { epoch, void_from })
        };
        if self.team.is_some() {
            let Relay {
                transport, access, ..
            } = *self.relay;
            match super::pull_control(self.state, transport, access, org, self.keys) {
                // The caller's own reading of the team log says what a removal means.
                Err(SyncError::Removed) => return Err(SyncError::Conflict),
                read => read?,
            };
            self.team = super::pull::team(self.state, self.keys)?;
        }
        let to = recipients(&op, replay.roster.as_ref(), self.team.as_ref())?;
        let clear = Clear::new(org.0, log.0, epoch, &new, Some((ours, old)), &to)
            .map_err(|_| SyncError::Conflict)?;
        let entry = self.signed(replay, epoch, &new, op, clear);
        replay.began(epoch, new);
        self.follow(replay, &entry, SyncError::Conflict)?;
        Ok(entry)
    }

    /// A control entry at the end of the log, `op` signed by this computer and sealed by `key`.
    /// What needs the kit's word carries it where the log's kit was typed. The kit itself grants the
    /// next one, which no folder is then too full for.
    fn signed(
        &self,
        replay: &Replay<'_>,
        epoch: u32,
        key: &EpochKey,
        op: Op,
        clear: Clear,
    ) -> Entry {
        let kit = replay
            .roster
            .as_ref()
            .and_then(|roster| kit_for(roster, &op, self.kits));
        let grants_kit =
            matches!(&op, Op::Folder(FolderOp::Grant { member }) if member.right == Held::Recover);
        self.entry(epoch, Vec::new(), |entry| {
            let at = position(entry);
            let signed = match kit {
                Some((id, kit)) if grants_kit => SignedOp::new(op, id, &kit, &at, &clear),
                kit => {
                    let mut signed = SignedOp::new(op, self.device, &self.identity, &at, &clear);
                    if let Some((id, kit)) = kit {
                        signed.approve(id, &kit, &at, &clear);
                    }
                    signed
                }
            };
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
        if !matches!(replay.step(entry), Step::Control | Step::Void { .. }) {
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
    /// left out.
    fn commit(
        &mut self,
        key: &EpochKey,
        epoch: u32,
        ready: &[Ready<'_>],
        pushed: &mut Pushed,
    ) -> Result<(), SyncError> {
        if ready.is_empty() {
            return Ok(());
        }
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
                pushed.seqs.extend(seqs);
            }
            Err(SyncError::Refused(413)) if ready.len() == 1 => {
                pushed.left_out.push(ready[0].local.file);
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

    /// A received note about to be sent with a new body is this computer's work too. Marked
    /// before the commit, so a death once the relay has it leaves no note for a wipe to delete.
    fn mark_edited(&self, taken: &[Ready<'_>]) -> Result<(), SyncError> {
        let log = self.relay.log;
        for Ready { local, change, .. } in taken {
            if !matches!(change.act, Act::Put { .. } | Act::Canary { .. }) {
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
                    Act::Put { .. } | Act::Canary { .. } => local.body.clone(),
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
        self.state.intend(log, &rows).map_err(store)?;
        self.state.written(log, &files, None).map_err(store)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_carries_the_newest_1000_removed_keys_and_every_other() {
        let one = |n: u64, right| {
            let mut key = [0; 32];
            key[..8].copy_from_slice(&n.to_be_bytes());
            Listing {
                key,
                right,
                not_after: None,
            }
        };
        let mut list = vec![one(0, Held::Admin)];
        list.extend((1..=1500).map(|n| one(n, Held::Removed { until_seq: n })));
        list.push(one(2000, Held::Write));

        let left = newest_removed(list);

        assert_eq!(left.len(), 1002);
        let oldest = left.iter().filter_map(|l| match l.right {
            Held::Removed { until_seq } => Some(until_seq),
            _ => None,
        });
        assert_eq!(oldest.min(), Some(501));
    }
}
