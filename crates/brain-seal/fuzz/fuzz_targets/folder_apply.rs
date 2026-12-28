#![no_main]

use std::collections::HashSet;
use std::sync::LazyLock;

use arbitrary::Arbitrary;
use brain_seal::{
    Anchor, Clear, Device, Folder, FolderOp, Held, Id, Listing, Member, Op, Position,
};

#[path = "../pool.rs"]
mod pool;

use pool::{Part, Pool, Steps, clear, epoch_of, hash, is_wrong, near, pick, position, sealable};

const LOG: [u8; 16] = [3; 16];

static POOL: LazyLock<Pool> = LazyLock::new(Pool::new);

/// A folder of an admin and a recovery key, and one of an admin alone, made once for every input to
/// copy.
static STARTS: LazyLock<[Start; 2]> = LazyLock::new(|| [Start::new(true), Start::new(false)]);

/// The first folder listing all an admin can: itself, the recovery key, two of the pool's computers,
/// which can be revoked, and 396 more. The first of the two has been revoked and its place filled.
/// And the same folder with all but one of the places that only a recovery key fills taken too.
static FULL: LazyLock<[Start; 2]> = LazyLock::new(|| [Start::full(0), Start::full(7)]);

#[derive(Debug, Arbitrary)]
enum Kind {
    /// `keys` are those of `n` unless given and under 64, and `one` takes one field from another
    /// computer.
    Grant {
        n: u8,
        keys: Option<u8>,
        one: Option<(u8, u8)>,
        right: u8,
        ends: Option<u64>,
    },
    Revoke(u8),
    /// The next epoch unless given.
    NewEpoch(Option<u32>),
}

#[derive(Debug, Arbitrary)]
struct Step {
    by: u8,
    /// Whose access key sent it, its signer's unless given.
    author: Option<u8>,
    kind: Kind,
    /// The clear part, the one the operation asks for unless given.
    clear: Option<(u8, Option<u32>)>,
    /// The entry's epoch, the one the operation asks for unless given.
    epoch: Option<u32>,
    /// Which of `author`, `clear` and `epoch` are given, and whether an end date may be past the
    /// relay's. Seldom any: most steps are shaped to be taken.
    odd: u8,
}

fn member_of(of: Device, right: Held, not_after: Option<u64>) -> Member {
    Member {
        device: of.id,
        computer: of.computer,
        identity: of.identity,
        wrap: of.wrap,
        access: of.access,
        right,
        not_after,
    }
}

/// The member under `n`'s id with the keys of `keys`, and `one` field of either from another.
fn member(n: u8, keys: u8, one: Option<(u8, u8)>, right: Held, not_after: Option<u64>) -> Member {
    let mut of = POOL.device(keys);
    of.id = POOL.device(n).id;
    member_of(POOL.with_one(of, one), right, not_after)
}

/// Where an input starts: a folder, the number of its next entry, and who was revoked since the
/// epoch began and not granted again, by this target's own count.
#[derive(Clone)]
struct Start {
    folder: Folder,
    next: u64,
    left: HashSet<Id>,
}

impl Start {
    fn new(kit: bool) -> Start {
        let mut members = vec![member(0, 0, None, Held::Admin, None)];
        members.extend(kit.then(|| member(5, 5, None, Held::Recover, None)));
        let create = Op::Folder(FolderOp::Create {
            name: "notes".into(),
            members: members.clone(),
        });
        let (at, first) = (position(LOG, 1, 1), clear(members.len(), None));
        let signed = POOL.sign(0, create, &at, &first);
        let author = POOL.device(0).access;
        let anchor = Anchor::Pinned(hash(1));
        let folder = Folder::create(&signed, &at, &first, hash(1), author, &anchor).unwrap();
        assert_eq!(state(&folder), State::of(members, 1, false));
        Start {
            folder,
            next: 2,
            left: HashSet::new(),
        }
    }

    fn full(by_kit: u16) -> Start {
        let mut start = Start::new(true);
        let pool = [1, 2].map(|n| member(n, n, None, Held::Read, None));
        let filler = |tag| member_of(POOL.filler(tag), Held::Read, None);
        let grant = |member| FolderOp::Grant { member };
        let listed = pool.into_iter().chain((0..396).map(filler)).map(grant);
        let revoke = FolderOp::Revoke {
            device: POOL.device(1).id,
        };
        let ops = listed.chain([revoke, grant(filler(396))]).map(|op| (0, op));
        let extra = (397..397 + by_kit).map(filler).map(|m| (5, grant(m)));
        for (by, op) in ops.chain(extra) {
            let part = due(&state(&start.folder), &op);
            let taken = start.send(by, &op, POOL.device(by).access, 1, &part);
            assert!(taken, "refused at a start");
        }
        start
    }

    /// Sends the next entry and holds the folder to this target: both take it and leave the same
    /// state, or both refuse it and it changes nothing. Says whether it was taken.
    fn send(&mut self, n: u8, op: &FolderOp, author: [u8; 32], epoch: u32, part: &Clear) -> bool {
        let before = state(&self.folder);
        let at = position(LOG, self.next, epoch);
        let judged = judge(&before, n, op, author, &at, part, &mut self.left);
        let signed = POOL.sign(n, Op::Folder(op.clone()), &at, part);
        let got = self
            .folder
            .apply(&signed, &at, part, hash(self.next), author);
        let taken = got.is_ok();
        let why = (got.err(), judged.as_ref().err().copied());
        let expected = judged.map_or((false, before), |after| (true, after));
        assert_eq!((taken, state(&self.folder)), expected, "{why:?}");
        self.next += 1;
        taken
    }
}

fn is_revoked(member: &Member) -> bool {
    matches!(member.right, Held::Removed { .. })
}

/// All a reader can ask of a folder: a refused entry changes none of it, and a taken one leaves
/// what this target says it leaves.
#[derive(Debug, PartialEq)]
struct State {
    log: Id,
    name: String,
    members: Vec<Member>,
    epoch: u32,
    left_in_epoch: bool,
    listed: Vec<Listing>,
}

impl State {
    /// The state of this target's folder with these members. The relay lists each key with its
    /// member's right and end date.
    fn of(members: Vec<Member>, epoch: u32, left_in_epoch: bool) -> State {
        let listed = members.iter().map(|m| Listing {
            key: m.access,
            right: m.right,
            not_after: m.not_after,
        });
        State {
            log: LOG,
            name: "notes".into(),
            listed: listed.collect(),
            members,
            epoch,
            left_in_epoch,
        }
    }
}

fn state(folder: &Folder) -> State {
    State {
        log: folder.log(),
        name: folder.name().into(),
        members: folder.members(),
        epoch: folder.epoch(),
        left_in_epoch: folder.left_in_epoch(),
        listed: folder.access_list(),
    }
}

/// The epoch `op` starts, if it starts one.
fn starts(op: &FolderOp) -> Option<u32> {
    match op {
        FolderOp::NewEpoch { epoch } => Some(*epoch),
        _ => None,
    }
}

/// The clear part an entry of `op` has: one wrap for each new recipient, and on a new epoch alone a
/// back link to the epoch before.
fn due(before: &State, op: &FolderOp) -> Clear {
    let mut listed = before.members.iter().filter(|m| !is_revoked(m));
    let wraps = match op {
        FolderOp::Grant { member } => usize::from(!listed.any(|m| m.device == member.device)),
        FolderOp::NewEpoch { .. } => listed.count(),
        _ => 0,
    };
    clear(wraps, starts(op).map(|_| before.epoch))
}

/// The members a `Grant` of `member` by one with the right `by` leaves, from the rules of
/// `DESIGN.md`, or why it is refused.
fn granted(
    mut members: Vec<Member>,
    by: Held,
    member: &Member,
) -> Result<Vec<Member>, &'static str> {
    // A right is one a computer holds, a recovery key has no end date and no other's is past what
    // the relay holds, and a key can be wrapped to it.
    let most = match member.right {
        Held::Recover => None,
        _ => Some(9_007_199_254_740_991),
    };
    if is_revoked(member) || member.not_after > most || !sealable(&member.wrap) {
        return Err("right");
    }
    // At most 400 listed, and 8 more that a recovery key grants or that are one. A new or revoked
    // computer takes a place, as does a recovery key made an ordinary one.
    let recovers = |right| right == Held::Recover;
    let has_one = |m: &Member| {
        m.device == member.device
            && !is_revoked(m)
            && (!recovers(m.right) || recovers(member.right))
    };
    let others = |m: &&Member| !is_revoked(m) && m.device != member.device;
    let places = if recovers(by) || recovers(member.right) {
        408
    } else {
        400
    };
    if !members.iter().any(has_one) && members.iter().filter(others).count() >= places {
        return Err("full");
    }
    // No two share an id or a key, a revoked one's included.
    let mut other = members.iter().filter(|m| m.device != member.device);
    if other.any(|m| {
        m.identity == member.identity || m.wrap == member.wrap || m.access == member.access
    }) {
        return Err("listed");
    }
    match members.iter_mut().find(|m| m.device == member.device) {
        Some(held) => {
            // A computer's keys never change under its id.
            let old = (&held.identity, &held.wrap, held.access);
            if old != (&member.identity, &member.wrap, member.access) {
                return Err("new keys under an id");
            }
            *held = member.clone();
        }
        None => members.push(member.clone()),
    }
    Ok(members)
}

/// What this target says of an entry: the state it leaves, or why it is refused. `n` is the pool's
/// computer that signed it, `author` the key that sent it, and `left` changes only where the entry
/// is taken.
fn judge(
    before: &State,
    n: u8,
    op: &FolderOp,
    author: [u8; 32],
    at: &Position,
    part: &Clear,
    left: &mut HashSet<Id>,
) -> Result<State, &'static str> {
    // Its signer is listed and not revoked, signed under the identity listed, and sent it.
    let by = POOL.device(n).id;
    let mut listed = before.members.iter().filter(|m| !is_revoked(m));
    let signer = listed.find(|m| m.device == by).ok_or("unlisted")?;
    if signer.identity != POOL.device(n).identity {
        return Err("signed by another");
    }
    if signer.access != author {
        return Err("sent by another");
    }
    // An admin writes anything, the recovery key only grants and new epochs.
    match signer.right {
        Held::Admin => {}
        Held::Recover if !matches!(op, FolderOp::Revoke { .. }) => {}
        _ => return Err("may not write it"),
    }
    let new = starts(op);
    if at.epoch != epoch_of(before.epoch, new)? {
        return Err("the entry's epoch");
    }
    if *part != due(before, op) {
        return Err("the clear part");
    }
    let mut left_after = left.clone();
    let mut members = before.members.clone();
    match op {
        FolderOp::Grant { member } => {
            members = granted(members, signer.right, member)?;
            left_after.remove(&member.device);
        }
        FolderOp::Revoke { device } => {
            let mut listed = members.iter_mut().filter(|m| !is_revoked(m));
            let member = listed.find(|m| m.device == *device);
            let member = member.ok_or("revokes none listed")?;
            member.right = Held::Removed { until_seq: at.seq };
            member.not_after = None;
            left_after.insert(*device);
        }
        FolderOp::NewEpoch { .. } => left_after.clear(),
        // Not sent here: a plain test does.
        FolderOp::Create { .. } => return Err("a second create"),
    }
    // A folder that lists a recovery key keeps one, as every folder does an admin with no end date.
    let kit = |m: &Member| m.right == Held::Recover;
    if before.members.iter().any(kit) && !members.iter().any(kit) {
        return Err("no recovery key left");
    }
    let stays = |m: &Member| m.right == Held::Admin && m.not_after.is_none();
    if !members.iter().any(stays) {
        return Err("no admin left");
    }
    *left = left_after;
    let epoch = new.unwrap_or(before.epoch);
    Ok(State::of(members, epoch, !left.is_empty()))
}

libfuzzer_sys::fuzz_target!(|input: (u8, Steps<Step>)| {
    let (from, steps) = input;
    // Few start full, which is slow.
    let mut log = match from {
        252.. => FULL[usize::from(from) % 2].clone(),
        _ => STARTS[usize::from(from) % 2].clone(),
    };
    for step in steps.0 {
        let before = state(&log.folder);
        let ids: Vec<Id> = before.members.iter().map(|m| m.device).collect();
        let listed = before.members.iter().filter(|m| !is_revoked(m));
        let listed: Vec<Id> = listed.map(|m| m.device).collect();
        let odd = |part| is_wrong(step.odd, part);
        let op = match step.kind {
            Kind::Grant {
                n,
                keys,
                one,
                right,
                ends,
            } => {
                let right = match right % 5 {
                    0 => Held::Read,
                    1 => Held::Write,
                    2 => Held::Admin,
                    3 => Held::Recover,
                    _ => Held::Removed {
                        until_seq: log.next,
                    },
                };
                let n = pick(n, &ids);
                let keys = keys.filter(|keys| *keys < 64).unwrap_or(n);
                let ends = ends.map(|at| if odd(Part::Ends) { at } else { at >> 11 });
                FolderOp::Grant {
                    member: member(n, keys, one, right, ends),
                }
            }
            Kind::Revoke(n) => FolderOp::Revoke {
                device: POOL.device(pick(n, &ids)).id,
            },
            Kind::NewEpoch(epoch) => FolderOp::NewEpoch {
                epoch: epoch.unwrap_or(before.epoch.saturating_add(1)),
            },
        };
        let asked = starts(&op).unwrap_or(before.epoch);
        let epoch = step.epoch.filter(|_| odd(Part::Epoch)).unwrap_or(asked);
        let part = due(&before, &op);
        let wrong = step.clear.filter(|_| odd(Part::Clear));
        let part = wrong.map_or(part.clone(), |(wraps, from)| near(&part, wraps, from));
        let n = pick(step.by, &listed);
        let by = POOL.device(n).id;
        let signer = before.members.iter().find(|m| m.device == by);
        let own = signer.map_or(POOL.device(n).access, |m| m.access);
        let given = step.author.filter(|_| odd(Part::Author));
        let author = given.map_or(own, |n| POOL.device(n).access);
        log.send(n, &op, author, epoch, &part);
    }
});
