//! Writing control operations: one commit of the operations, a `NewEpoch` after them and the
//! access list the state they leave gives, so a log never holds one without the others.

use brain_seal::{
    Canonical, Clear, EpochKey, FolderOp, Held, Op, Payload, Sealed, SignedOp, TeamOp, seal_payload,
};
use brain_wire::{AccessState, AccessWrite, Commit, Entry, Head, Id, Listed, Right, SUITE};

use super::relay::Relay;
use super::replay::{Replay, Roster, Step, position};
use super::{SyncError, store};
use crate::keys::{Access, Keys};
use crate::state::State;
use crate::transport::Transport;

/// Commits `ops` under the log's epoch, then a `NewEpoch` whose key is wrapped to every computer
/// the state they leave lists, with that state's access list, in one commit. The operations are
/// sealed under the outgoing epoch, so a computer they remove reads its own removal. `Conflict`
/// when the log or its list moved on: the caller pulls and asks again.
pub(crate) fn rotate(
    state: &State,
    transport: &dyn Transport,
    access: &Access,
    keys: &Keys,
    log: Id,
    ops: Vec<Op>,
) -> Result<(), SyncError> {
    let relay = Relay {
        transport,
        access,
        org: keys.org,
        log,
    };
    let mut head = state
        .high_water(log)
        .map_err(store)?
        .ok_or(SyncError::Conflict)?;
    let held = state.control(log).map_err(store)?;
    let held_refs: Vec<&Entry> = held.iter().collect();
    let team = match log == keys.org {
        true => None,
        false => super::pull::team(state, keys)?,
    };
    let anchor = match &team {
        Some(team) => brain_seal::Anchor::Team(team),
        None => brain_seal::Anchor::Pinned(keys.genesis),
    };
    let mut replay =
        Replay::new(&held_refs, &keys.seed, keys.org, anchor)?.ok_or(SyncError::Conflict)?;
    for entry in &held_refs {
        replay.step(entry);
    }
    let device = match &replay.roster {
        Some(Roster::Team(team)) => keys.device_in_team(team),
        Some(Roster::Folder(folder)) => keys.device_in_folder(folder),
        None => None,
    };
    let device = device.ok_or(SyncError::Removed)?;
    let ours = replay.epoch().ok_or(SyncError::Conflict)?;
    let listed: AccessState = relay.get("access")?;
    if listed.epoch != ours {
        return Err(SyncError::Conflict);
    }
    let identity = keys.seed.identity(keys.org.0);
    let old = EpochKey::from_bytes(&replay.key(ours).ok_or(SyncError::Conflict)?.to_bytes());
    let mut entries: Vec<Entry> = Vec::new();
    let mut write = |replay: &mut Replay<'_>, epoch: u32, op: Op, clear: Clear, key: &EpochKey| {
        let entry = sealed(keys, access, log, head, epoch, |entry| {
            let signed = SignedOp::new(op, device, &identity, &position(entry), &clear);
            Payload {
                sealed: seal_payload(key, &entry.header_bytes(), &Sealed::Op(signed).to_bytes()),
                clear,
            }
        });
        // The state must take each operation, or the commit says something it does not do.
        if !matches!(replay.step(&entry), Step::Control) {
            return Err(SyncError::Refused(400));
        }
        head = Head {
            seq: entry.seq,
            hash: entry.hash(),
        };
        entries.push(entry);
        Ok(())
    };
    for op in ops {
        write(&mut replay, ours, op, Clear::default(), &old)?;
    }
    let epoch = ours + 1;
    let new = EpochKey::random();
    let wraps = replay.recipients();
    let clear = Clear::new(keys.org.0, log.0, epoch, &new, Some((ours, &old)), &wraps)
        .map_err(|_| SyncError::Conflict)?;
    let op = match log == keys.org {
        true => Op::Team(TeamOp::NewEpoch { epoch }),
        false => Op::Folder(FolderOp::NewEpoch { epoch }),
    };
    replay.began(epoch, EpochKey::from_bytes(&new.to_bytes()));
    write(&mut replay, epoch, op, clear, &new)?;

    let hash_at = |seq: u64| {
        held.iter()
            .chain(&entries)
            .find(|e| e.seq == seq)
            .map(Entry::hash)
    };
    let list = match &replay.roster {
        Some(Roster::Team(team)) => team.access_list(),
        Some(Roster::Folder(folder)) => folder.access_list(),
        None => return Err(SyncError::Conflict),
    };
    let keys_listed = list
        .into_iter()
        .map(|l| {
            let right = match l.right {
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
                key: l.key,
                right,
                not_after: l.not_after,
            })
        })
        .collect::<Result<Vec<_>, SyncError>>()?;
    let commit = Commit {
        entries: entries.clone(),
        access: Some(AccessWrite {
            replaces: listed.version,
            epoch,
            keys: keys_listed,
        }),
    };
    relay.tell("entries", &commit)?;
    for entry in &entries {
        if !state.put_control(entry).map_err(store)? {
            return Err(SyncError::Forked);
        }
    }
    state.raise_high_water(log, head).map_err(store)
}

/// An entry at `head`'s end, its payload sealed by `seal` once its header is known.
fn sealed(
    keys: &Keys,
    access: &Access,
    log: Id,
    head: Head,
    epoch: u32,
    seal: impl FnOnce(&Entry) -> Payload,
) -> Entry {
    let mut entry = Entry {
        suite: SUITE,
        org: keys.org,
        log,
        seq: head.seq + 1,
        prev: head.hash,
        epoch,
        author: access.key.verifying_key().to_bytes(),
        blobs: Vec::new(),
        payload: Vec::new(),
        signature: [0; 64],
    };
    entry.payload = seal(&entry).to_bytes();
    entry.sign(&access.key);
    entry
}
