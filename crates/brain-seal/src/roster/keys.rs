//! The keys a log's entries give a computer, read from the log in order.

use crate::codec::Canonical;
use crate::roster::check::rule;
use crate::roster::{Anchor, Folder, FolderOp, Op, Team, TeamOp};
use crate::{BackCtx, DeviceSeed, EpochKey, Id, Payload, Position, Refused, Sealed, SignedOp};
use crate::{WrapCtx, WrapKind, WrapSecret, open_back_link, open_payload, unwrap};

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

/// The operation `entry` holds, if `key` is what it was sealed under.
fn operation(entry: &Logged, key: &EpochKey) -> Option<SignedOp> {
    let plain = open_payload(key, entry.header, &entry.payload.sealed).ok()?;
    match Sealed::from_bytes(&plain).ok()? {
        Sealed::Op(op) => Some(op),
        Sealed::Changes(_) => None,
    }
}

/// The keys of one log as one computer finds them, read in two passes. The first gathers every key
/// a clear wrap or a back link gives, as a candidate. The second goes over the same entries in
/// order: a candidate counts only once it opens an operation the log's state takes.
/// Anyone who writes entries can put a wrap or a link in one, so an entry gives one of each at most.
pub struct LogKeys {
    org: Id,
    secret: WrapSecret,
    candidates: Keys,
    /// The back links no key has opened yet: sequence, epoch and link.
    links: Vec<(u64, u32, Vec<u8>)>,
    known: Keys,
    /// The entry passed last, and the one before the one being judged.
    passed: Option<Position>,
    before: Option<Position>,
}

/// An entry opened, and the key it opened under.
pub struct Opened {
    pub sealed: Sealed,
    key: EpochKey,
}

impl LogKeys {
    pub fn new(seed: &DeviceSeed, org: Id) -> LogKeys {
        LogKeys {
            org,
            secret: seed.wrap_key(org).0,
            candidates: Keys::default(),
            links: Vec::new(),
            known: Keys::default(),
            passed: None,
            before: None,
        }
    }

    /// Takes what a run of the log's entries gives. The runs may come in any order; `settle` opens
    /// the links between them.
    pub fn gather(&mut self, run: &[Logged]) {
        // From the newest back, so the key a link holds is known before its entries are reached.
        for entry in run.iter().rev() {
            let at = &entry.position;
            let ctx = WrapCtx {
                kind: WrapKind::LogKey,
                org: self.org,
                log: at.log,
                epoch: at.epoch,
            };
            // A key already found for this entry saves opening its wraps, each an X-Wing operation.
            let wraps = &entry.payload.clear.wraps;
            let found = |key| operation(entry, key).is_some();
            if !wraps.is_empty() && !self.candidates.of(at.epoch).any(found) {
                let own = wraps.iter().find_map(|wrapped| {
                    let bytes = unwrap(&self.secret, &ctx, wrapped).ok()?;
                    let key = EpochKey::try_from(bytes.as_slice()).ok()?;
                    operation(entry, &key).map(|_| key)
                });
                if let Some(key) = own {
                    self.candidates.add(at.epoch, key);
                }
            }
            if let Some(link) = &entry.payload.clear.back
                && !self.link(at.log, at.epoch, link)
            {
                self.links.push((at.seq, at.epoch, link.clone()));
            }
        }
    }

    /// Opens the links left over, from the newest back, once every run is gathered.
    pub fn settle(&mut self, log: Id) {
        self.links.sort_by_key(|(seq, ..)| std::cmp::Reverse(*seq));
        for (_, epoch, link) in std::mem::take(&mut self.links) {
            self.link(log, epoch, &link);
        }
    }

    /// Whether a candidate of `epoch` opened its back link, whose key is then a candidate too.
    fn link(&mut self, log: Id, epoch: u32, link: &[u8]) -> bool {
        let org = self.org;
        let ctx = BackCtx { org, log, epoch };
        let open = |key| open_back_link(key, &ctx, link).ok();
        let older = self.candidates.of(epoch).find_map(open);
        let Some((from, old)) = older else {
            return false;
        };
        self.candidates.add(from, old);
        true
    }

    /// Notes the next entry of the second pass, whatever it holds, before it is opened. A reader
    /// that keeps the control entries only passes those.
    pub fn pass(&mut self, position: &Position) {
        self.before = self.passed.replace(*position);
    }

    /// What `entry` holds, if a key opens it. Once a key of the epoch has counted no other is
    /// tried: a log has one key an epoch.
    pub fn open(&self, entry: &Logged) -> Option<Opened> {
        let epoch = entry.position.epoch;
        let keys = match self.known.of(epoch).next() {
            Some(_) => &self.known,
            None => &self.candidates,
        };
        keys.of(epoch).find_map(|key| {
            let plain = open_payload(key, entry.header, &entry.payload.sealed).ok()?;
            Some(Opened {
                sealed: Sealed::from_bytes(&plain).ok()?,
                // Its own copy, so `keep` can take it.
                key: EpochKey::from_bytes(&key.to_bytes()),
            })
        })
    }

    /// Whether the rotation `entry` can be followed: its back link opens under its key to a key
    /// already counted, and a voiding one starts an epoch no entry before it was under. The state
    /// holds no key and holds the link to the epoch it is at.
    pub fn follows(&self, entry: &Logged, opened: &Opened) -> bool {
        let Sealed::Op(op) = &opened.sealed else {
            return true;
        };
        let (Op::Team(TeamOp::NewEpoch { void_from, .. })
        | Op::Folder(FolderOp::NewEpoch { void_from, .. })) = &op.op
        else {
            return true;
        };
        let Position { log, epoch, .. } = entry.position;
        let neighbour = |p: &Position| p.seq.checked_add(1) == Some(entry.position.seq);
        let before = self.before.filter(neighbour);
        if void_from.is_some() && before.is_some_and(|before| before.epoch >= epoch) {
            return false;
        }
        let org = self.org;
        let ctx = BackCtx { org, log, epoch };
        let link = entry.payload.clear.back.as_deref();
        link.and_then(|link| open_back_link(&opened.key, &ctx, link).ok())
            .is_some_and(|(from, key)| {
                let held = self.known.of(from).next();
                held.is_some_and(|old| old.to_bytes() == key.to_bytes())
            })
    }

    /// Counts the key of an entry the state took.
    pub fn keep(&mut self, entry: &Logged, opened: Opened) {
        self.known.add(entry.position.epoch, opened.key);
    }

    /// Adds a key this computer made, for the entry it is about to write.
    pub fn made(&mut self, epoch: u32, key: EpochKey) {
        self.candidates.add(epoch, key);
    }

    /// The epochs a key has counted for.
    pub fn epochs(&self) -> impl Iterator<Item = u32> {
        self.known.0.iter().map(|(epoch, _)| *epoch)
    }

    /// The key counted for `epoch`.
    pub fn key(&self, epoch: u32) -> Option<&EpochKey> {
        self.known.of(epoch).next()
    }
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
                let team = Team::from_genesis(op, position, clear, entry.hash)?;
                Ok(State::Team(Box::new(team)))
            }
            Op::Folder(_) => {
                let folder = Folder::create(op, position, clear, entry.hash, anchor)?;
                Ok(State::Folder(Box::new(folder)))
            }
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

/// Every epoch key `seed`'s computer can read from `entries`: a log's control entries in order,
/// from its first, with or without the file entries between them.
/// Both passes of `LogKeys` over a log in hand. A team log's anchor is `Pinned` on its genesis
/// hash. A folder log's first entry signed by a computer the `Team` anchor does not list yet is
/// `Refused::NotYet`, so the caller pulls the team log again and reads this log once more, and a
/// `Rules` of a version not known here is `Refused::Newer`. The caller checks that each `hash` is
/// of its header and payload.
pub fn log_keys(
    entries: &[Logged],
    seed: &DeviceSeed,
    org: Id,
    anchor: &Anchor,
) -> Result<Vec<(u32, EpochKey)>, Refused> {
    in_order(entries, org)?;
    let mut keys = LogKeys::new(seed, org);
    keys.gather(entries);
    let Some((first, rest)) = entries.split_first() else {
        return Ok(Vec::new());
    };
    keys.pass(&first.position);
    // With no key for the first entry this computer was never given the log.
    let Some(opened) = keys.open(first) else {
        return Ok(Vec::new());
    };
    let Sealed::Op(op) = &opened.sealed else {
        return Ok(Vec::new());
    };
    let mut state = State::first(first, op, anchor)?;
    keys.keep(first, opened);
    for entry in rest {
        keys.pass(&entry.position);
        let Some(opened) = keys.open(entry).filter(|o| keys.follows(entry, o)) else {
            continue;
        };
        let Sealed::Op(op) = &opened.sealed else {
            continue;
        };
        // A refused entry changes nothing and the log goes on.
        match state.apply(entry, op) {
            Ok(()) => keys.keep(entry, opened),
            Err(Refused::Newer) => return Err(Refused::Newer),
            Err(Refused::NotYet | Refused::Rule(_)) => {}
        }
    }
    let mut keys = keys.known.0;
    keys.sort_by_key(|(epoch, _)| *epoch);
    Ok(keys)
}
