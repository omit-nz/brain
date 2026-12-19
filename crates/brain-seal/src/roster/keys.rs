//! The keys a log's entries give a computer, read from the log in order.

use crate::codec::Canonical;
use crate::roster::check::rule;
use crate::roster::{Anchor, Folder, FolderOp, Op, Team, TeamOp};
use crate::{BackCtx, DeviceSeed, EpochKey, Id, Payload, Position, Refused, Sealed, SignedOp};
use crate::{WrapCtx, WrapKind, open_back_link, open_payload, unwrap};

/// An entry as it reaches this crate, which has no entry type: its place, its hash, the header
/// bytes its payload is sealed against, and the payload.
#[derive(Debug, Clone, Copy)]
pub struct Logged<'a> {
    pub position: Position,
    pub hash: [u8; 32],
    pub header: &'a [u8],
    pub payload: &'a Payload,
}

/// Keys by epoch, each held once.
#[derive(Default)]
struct Keys(Vec<(u32, EpochKey)>);

impl Keys {
    fn add(&mut self, epoch: u32, key: EpochKey) {
        let held = |(e, k): &(u32, EpochKey)| *e == epoch && k.to_bytes() == key.to_bytes();
        if !self.0.iter().any(held) {
            self.0.push((epoch, key));
        }
    }

    fn of(&self, epoch: u32) -> impl Iterator<Item = &EpochKey> {
        let found = self.0.iter().filter(move |(e, _)| *e == epoch);
        found.map(|(_, key)| key)
    }
}

/// Every key that a clear wrap to `seed`'s computer, or a back link under one, might be. Anyone
/// who writes entries can add to these, so none counts yet.
fn candidates(entries: &[Logged], seed: &DeviceSeed, org: Id) -> Keys {
    let secret = seed.wrap_key(org).0;
    let mut keys = Keys::default();
    for entry in entries {
        let ctx = WrapCtx {
            kind: WrapKind::LogKey,
            org,
            log: entry.position.log,
            epoch: entry.position.epoch,
        };
        for wrapped in &entry.payload.clear.wraps {
            let key = unwrap(&secret, &ctx, wrapped)
                .and_then(|bytes| EpochKey::try_from(bytes.as_slice()));
            if let Ok(key) = key {
                keys.add(ctx.epoch, key);
            }
        }
    }
    // A link holds an older key, so from the newest back each key is found before it is needed.
    for entry in entries.iter().rev() {
        let Some(link) = &entry.payload.clear.back else {
            continue;
        };
        let ctx = BackCtx {
            org,
            log: entry.position.log,
            epoch: entry.position.epoch,
        };
        let found: Vec<_> = keys
            .of(ctx.epoch)
            .filter_map(|key| open_back_link(key, &ctx, link).ok())
            .collect();
        for (from, old) in found {
            keys.add(from, old);
        }
    }
    keys
}

/// The operation of `entry` and the candidate that opened it, if it holds one and a key does.
fn open<'a>(entry: &Logged, keys: &'a Keys) -> Option<(&'a EpochKey, SignedOp)> {
    keys.of(entry.position.epoch).find_map(|key| {
        let plain = open_payload(key, entry.header, &entry.payload.sealed).ok()?;
        match Sealed::from_bytes(&plain).ok()? {
            Sealed::Op(op) => Some((key, op)),
            Sealed::Changes(_) => None,
        }
    })
}

/// A log's state while it is read.
enum State {
    Team(Box<Team>),
    Folder(Box<Folder>),
}

impl State {
    fn first(entry: &Logged, op: &SignedOp, anchor: &Anchor) -> Result<State, Refused> {
        let (position, clear) = (&entry.position, &entry.payload.clear);
        match &op.op {
            Op::Team(_) => {
                if !matches!(anchor, Anchor::Pinned(pin) if *pin == entry.hash) {
                    return rule("pinned");
                }
                let team = Team::from_genesis(op, position, clear, entry.hash)?;
                Ok(State::Team(Box::new(team)))
            }
            Op::Folder(_) => {
                let folder = Folder::create(op, position, clear, entry.hash, anchor)?;
                Ok(State::Folder(Box::new(folder)))
            }
        }
    }

    fn epoch(&self) -> u32 {
        match self {
            State::Team(team) => team.epoch(),
            State::Folder(folder) => folder.epoch(),
        }
    }

    fn apply(&mut self, entry: &Logged, op: &SignedOp) -> Result<(), Refused> {
        let (position, clear) = (&entry.position, &entry.payload.clear);
        match self {
            State::Team(team) => team.apply(op, position, clear, entry.hash),
            State::Folder(folder) => folder.apply(op, position, clear, entry.hash),
        }
    }
}

/// Whether `entry`'s back link opens under `new` to the key already known for the epoch before. A
/// reader that does not hold that key has nothing to hold the link to.
fn links(entry: &Logged, new: &EpochKey, from: u32, known: &Keys, org: Id) -> bool {
    let Some(old) = known.of(from).next() else {
        return true;
    };
    let ctx = BackCtx {
        org,
        log: entry.position.log,
        epoch: entry.position.epoch,
    };
    let link = entry.payload.clear.back.as_deref();
    link.and_then(|link| open_back_link(new, &ctx, link).ok())
        .is_some_and(|(epoch, key)| epoch == from && key.to_bytes() == old.to_bytes())
}

/// Every epoch key `seed`'s computer can read from `entries`, which are a whole log in order.
/// First every clear wrap and back link gives a candidate, then the log is verified forward: a
/// candidate counts only once it opens its entry's `SignedOp` and the operation verifies and is
/// authorised. A team log's anchor is `Pinned` on its genesis hash. A folder log's first entry
/// signed by a computer the `Team` anchor does not list yet is `Refused::NotYet`, so the caller
/// pulls the team log again and reads this log once more.
pub fn log_keys(
    entries: &[Logged],
    seed: &DeviceSeed,
    org: Id,
    anchor: &Anchor,
) -> Result<Vec<(u32, EpochKey)>, Refused> {
    let candidates = candidates(entries, seed, org);
    let Some((first, rest)) = entries.split_first() else {
        return Ok(Vec::new());
    };
    // With no key for the first entry this computer was never given the log.
    let Some((key, op)) = open(first, &candidates) else {
        return Ok(Vec::new());
    };
    if first.position.org != org {
        return rule("position");
    }
    let mut state = State::first(first, &op, anchor)?;
    let mut known = Keys::default();
    known.add(first.position.epoch, EpochKey::from_bytes(&key.to_bytes()));
    for entry in rest {
        let Some((key, op)) = open(entry, &candidates) else {
            continue;
        };
        let rotates = matches!(
            op.op,
            Op::Team(TeamOp::NewEpoch { .. }) | Op::Folder(FolderOp::NewEpoch { .. })
        );
        if rotates && !links(entry, key, state.epoch(), &known, org) {
            continue;
        }
        // A refused entry changes nothing and the log goes on.
        if state.apply(entry, &op).is_ok() {
            known.add(entry.position.epoch, EpochKey::from_bytes(&key.to_bytes()));
        }
    }
    let mut keys = known.0;
    keys.sort_by_key(|(epoch, _)| *epoch);
    keys.dedup_by_key(|(epoch, _)| *epoch);
    Ok(keys)
}
