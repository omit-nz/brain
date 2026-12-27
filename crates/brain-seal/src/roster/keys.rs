//! The keys a log's entries give a computer, read from the log in order.

use std::cell::LazyCell;

use crate::codec::Canonical;
use crate::roster::check::rule;
use crate::roster::{Anchor, Folder, FolderOp, Op, Team, TeamOp};
use crate::{BackCtx, DeviceSeed, EpochKey, Id, Payload, Position, Refused, Sealed, SignedOp};
use crate::{WrapCtx, WrapKind, open_back_link, open_payload, unwrap};

/// An entry as it reaches this crate, which has no entry type: its place, its hash, the access key
/// that signed it, the header bytes its payload is sealed against, and the payload.
#[derive(Debug, Clone, Copy)]
pub struct Logged<'a> {
    pub position: Position,
    pub hash: [u8; 32],
    pub author: [u8; 32],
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

/// The operation `entry` holds, if `key` is what it was sealed under.
fn operation(entry: &Logged, key: &EpochKey) -> Option<SignedOp> {
    let plain = open_payload(key, entry.header, &entry.payload.sealed).ok()?;
    match Sealed::from_bytes(&plain).ok()? {
        Sealed::Op(op) => Some(op),
        Sealed::Changes(_) => None,
    }
}

/// The keys that the clear wraps `own` opens, and back links under those, give. Anyone who
/// writes entries can put either in one, so a key is kept only if the entry it came with is an
/// operation, sealed under the wrapped key or, for a link, under the key that opens the link: at
/// most two for each entry, one from a wrap and one from its link, whatever a writer stuffs in.
fn candidates(
    entries: &[Logged],
    org: Id,
    mut own: impl FnMut(&WrapCtx, &[u8]) -> Option<EpochKey>,
) -> Keys {
    let mut keys = Keys::default();
    // From the newest epoch back, so the key a link holds is known before its entries are reached.
    for run in entries
        .chunk_by(|a, b| a.position.epoch == b.position.epoch)
        .rev()
    {
        // Forward in an epoch: the entry that gives its key comes before the files sealed under it.
        for entry in run {
            let epoch = entry.position.epoch;
            let ctx = WrapCtx {
                kind: WrapKind::LogKey,
                org,
                log: entry.position.log,
                epoch,
            };
            if entry.payload.clear.wraps.is_empty() {
                continue;
            }
            // Each wrap costs an X-Wing operation, and an entry a held key opens gives no other.
            let sealed = &entry.payload.sealed;
            if keys
                .of(epoch)
                .any(|key| open_payload(key, entry.header, sealed).is_ok())
            {
                continue;
            }
            let found = entry.payload.clear.wraps.iter().find_map(|wrapped| {
                let key = own(&ctx, wrapped)?;
                operation(entry, &key).map(|_| key)
            });
            if let Some(key) = found {
                keys.add(epoch, key);
            }
        }
        // The links after the wraps: a computer listed late in an epoch has its key only now.
        for entry in run {
            let Some(link) = &entry.payload.clear.back else {
                continue;
            };
            let epoch = entry.position.epoch;
            let ctx = BackCtx {
                org,
                log: entry.position.log,
                epoch,
            };
            let older = keys
                .of(epoch)
                .find(|key| operation(entry, key).is_some())
                .and_then(|key| open_back_link(key, &ctx, link).ok());
            if let Some((from, old)) = older {
                keys.add(from, old);
            }
        }
    }
    keys
}

/// The operation of `entry` and the key that opened it. Once a key of the epoch has counted no
/// other is tried: a log has one key an epoch.
fn open<'a>(
    entry: &Logged,
    known: &'a Keys,
    candidates: &'a Keys,
) -> Option<(&'a EpochKey, SignedOp)> {
    let epoch = entry.position.epoch;
    let settled = known.of(epoch).next().is_some();
    let keys = if settled { known } else { candidates };
    keys.of(epoch)
        .find_map(|key| operation(entry, key).map(|op| (key, op)))
}

/// Holds for entries of one log in order, from entry 1. A reader keeps the control entries only,
/// so the file entries between them are gaps; neighbours are held to the chain, and the caller
/// checks the rest of it as entries arrive.
fn in_order(entries: &[Logged], org: Id) -> Result<(), Refused> {
    let mut before: Option<&Logged> = None;
    for entry in entries {
        let at = &entry.position;
        let follows = match before {
            None => (at.org, at.seq, at.prev) == (org, 1, [0; 32]),
            Some(last) => {
                let next = last.position.seq.checked_add(1) == Some(at.seq);
                (at.org, at.log) == (last.position.org, last.position.log)
                    && at.seq > last.position.seq
                    && (!next || at.prev == last.hash)
            }
        };
        if !follows {
            return rule("position");
        }
        before = Some(entry);
    }
    Ok(())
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
                let team = Team::from_genesis(op, position, clear, entry.hash, entry.author)?;
                Ok(State::Team(Box::new(team)))
            }
            Op::Folder(_) => {
                let folder = Folder::create(op, position, clear, entry.hash, entry.author, anchor)?;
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
            State::Team(team) => team.apply(op, position, clear, entry.hash, entry.author),
            State::Folder(folder) => folder.apply(op, position, clear, entry.hash, entry.author),
        }
    }
}

/// Whether `entry`'s back link opens under `new` to the key already counted for the epoch before,
/// which every reader of a log holds by the time it reaches a `NewEpoch`.
fn links(entry: &Logged, new: &EpochKey, from: u32, known: &Keys, org: Id) -> bool {
    let Some(old) = known.of(from).next() else {
        return false;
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

/// Every epoch key `seed`'s computer can read from `entries`: a log's control entries in order,
/// from its first, with or without the file entries between them.
/// First every clear wrap and back link gives a candidate, then the log is verified forward: a
/// candidate counts only once it opens its entry's `SignedOp` and the operation verifies and is
/// authorised. A team log's anchor is `Pinned` on its genesis hash. A folder log's first entry
/// signed by a computer the `Team` anchor does not list yet is `Refused::NotYet`, so the caller
/// pulls the team log again and reads this log once more. `apply` holds no key, so this is the one
/// place a back link is held to the key before it. The caller checks that the log is the one it
/// asked for, that each `hash` is of its header and payload, and that `author` signed it.
pub fn log_keys(
    entries: &[Logged],
    seed: &DeviceSeed,
    org: Id,
    anchor: &Anchor,
) -> Result<Vec<(u32, EpochKey)>, Refused> {
    // Made at the first wrap tried, so a log refused before that costs none.
    let secret = LazyCell::new(|| seed.wrap_key(org).0);
    keys_opened(entries, org, anchor, |ctx, wrapped| {
        let bytes = unwrap(&secret, ctx, wrapped).ok()?;
        EpochKey::try_from(bytes.as_slice()).ok()
    })
}

/// `log_keys` for a computer whose clear wraps `own` opens.
fn keys_opened(
    entries: &[Logged],
    org: Id,
    anchor: &Anchor,
    own: impl FnMut(&WrapCtx, &[u8]) -> Option<EpochKey>,
) -> Result<Vec<(u32, EpochKey)>, Refused> {
    in_order(entries, org)?;
    let Some((first, rest)) = entries.split_first() else {
        return Ok(Vec::new());
    };
    // Before a key is tried, each of which costs an X-Wing operation: a relay can serve any log.
    match anchor {
        Anchor::Pinned(pin) if *pin != first.hash => return rule("pinned"),
        Anchor::Team(team) if team.org() != org || first.position.log == org => {
            return rule("position");
        }
        _ => {}
    }
    let candidates = candidates(entries, org, own);
    // With no key for the first entry this computer was never given the log.
    let mut known = Keys::default();
    let Some((key, op)) = open(first, &known, &candidates) else {
        return Ok(Vec::new());
    };
    let mut state = State::first(first, &op, anchor)?;
    known.add(first.position.epoch, EpochKey::from_bytes(&key.to_bytes()));
    for entry in rest {
        let Some((key, op)) = open(entry, &known, &candidates) else {
            continue;
        };
        // Its own copy, so `known` can take it.
        let key = EpochKey::from_bytes(&key.to_bytes());
        let rotates = matches!(
            op.op,
            Op::Team(TeamOp::NewEpoch { .. }) | Op::Folder(FolderOp::NewEpoch { .. })
        );
        if rotates && !links(entry, &key, state.epoch(), &known, org) {
            continue;
        }
        // A refused entry changes nothing and the log goes on.
        if state.apply(entry, &op).is_ok() {
            known.add(entry.position.epoch, key);
        }
    }
    let mut keys = known.0;
    keys.sort_by_key(|(epoch, _)| *epoch);
    keys.dedup_by_key(|(epoch, _)| *epoch);
    Ok(keys)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Clear, seal_payload};

    const ORG: Id = [1; 16];

    fn position(seq: u64) -> Position {
        Position {
            org: ORG,
            log: [2; 16],
            seq,
            prev: [0; 32],
            epoch: 2,
        }
    }

    fn payload(key: &EpochKey, wraps: Vec<Vec<u8>>, back: Option<Vec<u8>>, body: &[u8]) -> Payload {
        Payload {
            clear: Clear { wraps, back },
            sealed: seal_payload(key, b"header", body),
        }
    }

    /// An operation sealed under `key`, whose one wrap is `[1]`.
    fn first(key: &EpochKey) -> Payload {
        let wraps = vec![vec![1]];
        let clear = Clear {
            wraps: wraps.clone(),
            back: None,
        };
        let op = Op::Folder(FolderOp::Revoke { device: [3; 16] });
        let signer = DeviceSeed::from_bytes(&[4; 32]).identity(ORG);
        let op = SignedOp::new(op, [4; 16], &signer, &position(1), &clear);
        payload(key, wraps, None, &Sealed::Op(op).to_bytes())
    }

    fn logged(payloads: &[Payload]) -> Vec<Logged<'_>> {
        let entry = |(seq, payload)| Logged {
            position: position(seq),
            hash: [0; 32],
            author: [0; 32],
            header: b"header",
            payload,
        };
        (1..).zip(payloads).map(entry).collect()
    }

    #[test]
    fn wraps_in_a_file_entry_are_not_opened_by_a_computer_that_holds_its_key() {
        let key = EpochKey::random();
        let payloads = [
            first(&key),
            payload(&key, vec![vec![9]; 400], None, b"a file"),
            payload(&key, vec![vec![9]; 400], None, b"a file"),
        ];
        let mut opened = 0;
        let keys = candidates(&logged(&payloads), ORG, |_, wrapped| {
            opened += 1;
            (wrapped == [1]).then(|| EpochKey::from_bytes(&key.to_bytes()))
        });
        assert_eq!(keys.0.len(), 1);
        assert_eq!(opened, 1);
    }

    #[test]
    fn no_wrap_of_a_log_behind_another_pin_is_opened() {
        let payloads = [first(&EpochKey::random())];
        let mut tried = 0;
        let got = keys_opened(&logged(&payloads), ORG, &Anchor::Pinned([9; 32]), |_, _| {
            tried += 1;
            None
        });
        assert_eq!(got.err(), Some(Refused::Rule("pinned")));
        assert_eq!(tried, 0);
    }

    /// The walk forward refuses such a key too. Here it is refused before it costs each later entry
    /// of its epoch a try.
    #[test]
    fn a_wrap_or_a_link_in_an_entry_that_is_no_operation_gives_no_candidate() {
        let (key, junk, older) = (EpochKey::random(), EpochKey::random(), EpochKey::random());
        let linked = Clear::new(ORG, [2; 16], 2, &key, Some((1, &older)), &[]).unwrap();
        let payloads = [
            first(&key),
            payload(&junk, vec![vec![2]], None, b"a file"),
            payload(&key, Vec::new(), linked.back, b"a file"),
        ];
        let keys = candidates(&logged(&payloads), ORG, |_, wrapped| {
            let opened = if wrapped == [1] { &key } else { &junk };
            Some(EpochKey::from_bytes(&opened.to_bytes()))
        });
        let held: Vec<_> = keys.0.iter().map(|(n, k)| (*n, *k.to_bytes())).collect();
        assert_eq!(held, [(2, *key.to_bytes())]);
    }

    #[test]
    fn each_entry_shaped_like_an_operation_brings_one_key_to_try() {
        let own: Vec<EpochKey> = (0..5).map(|_| EpochKey::random()).collect();
        let payloads: Vec<Payload> = own.iter().map(first).collect();
        let mut at = own.iter();
        let keys = candidates(&logged(&payloads), ORG, |_, _| {
            Some(EpochKey::from_bytes(&at.next()?.to_bytes()))
        });
        assert_eq!(keys.0.len(), 5);
    }
}
