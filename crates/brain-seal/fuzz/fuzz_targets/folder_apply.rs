#![no_main]

use std::collections::HashSet;
use std::sync::LazyLock;

use arbitrary::Arbitrary;
use brain_seal::{Anchor, Device, Folder, FolderOp, Held, Id, Listing, Member, Op, Position};

#[path = "../pool.rs"]
mod pool;

use pool::{ORG, Pool, Steps, clear, pick};

const LOG: [u8; 16] = [3; 16];

static POOL: LazyLock<Pool> = LazyLock::new(Pool::new);

/// A folder of an admin and a recovery key, made once for every input to copy.
static START: LazyLock<Folder> = LazyLock::new(start);

/// The same folder listing all an admin can: itself, the recovery key, two of the pool's computers,
/// which can be revoked, and 396 more. The first of the two has been revoked and its place filled.
static FULL: LazyLock<Folder> = LazyLock::new(full);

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
    /// Whether `author` and `clear` are given, and an end date may be past the relay's, which is
    /// seldom: most steps are shaped to be taken.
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

fn position(seq: u64, epoch: u32) -> Position {
    Position {
        org: ORG,
        log: LOG,
        seq,
        prev: [seq.saturating_sub(1) as u8; 32],
        epoch,
    }
}

fn start() -> Folder {
    let create = Op::Folder(FolderOp::Create {
        name: "notes".into(),
        members: vec![
            member(0, 0, None, Held::Admin, None),
            member(5, 5, None, Held::Recover, None),
        ],
    });
    let (at, first) = (position(1, 1), clear(2, None));
    let signed = POOL.sign(0, create, &at, &first);
    let author = POOL.device(0).access;
    let anchor = Anchor::Pinned([1; 32]);
    let folder = Folder::create(&signed, &at, &first, [1; 32], author, &anchor).unwrap();
    let members = vec![
        member(0, 0, None, Held::Admin, None),
        member(5, 5, None, Held::Recover, None),
    ];
    assert_eq!(state(&folder), State::of(members, 1, false));
    folder
}

fn full() -> Folder {
    let mut folder = start();
    let pool = [1, 2].map(|n| member(n, n, None, Held::Read, None));
    let filler = |tag| member_of(POOL.filler(tag), Held::Read, None);
    let grant = |member| FolderOp::Grant { member };
    let listed = pool.into_iter().chain((0..396).map(filler)).map(grant);
    let revoke = FolderOp::Revoke {
        device: POOL.device(1).id,
    };
    let mut left = HashSet::new();
    for (seq, op) in (2..).zip(listed.chain([revoke, grant(filler(396))])) {
        let before = state(&folder);
        let wraps = usize::from(matches!(op, FolderOp::Grant { .. }));
        let (at, part) = (position(seq, 1), clear(wraps, None));
        let signed = POOL.sign(0, Op::Folder(op.clone()), &at, &part);
        let author = POOL.device(0).access;
        folder
            .apply(&signed, &at, &part, [seq as u8; 32], author)
            .unwrap();
        assert_eq!(state(&folder), taken(&before, &op, seq, &mut left));
    }
    folder
}

fn is_revoked(member: &Member) -> bool {
    matches!(member.right, Held::Removed { .. })
}

/// The wraps an operation asks for: one for each new recipient.
fn wraps(folder: &Folder, op: &FolderOp) -> usize {
    let members = folder.members();
    let mut listed = members.iter().filter(|m| !is_revoked(m));
    match op {
        FolderOp::Grant { member } => usize::from(!listed.any(|m| m.device == member.device)),
        FolderOp::NewEpoch { .. } => listed.count(),
        _ => 0,
    }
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

/// The state `op`, taken as entry `seq`, leaves, as this target writes it down itself. `left` is
/// who was revoked since the epoch began and not granted again.
fn taken(before: &State, op: &FolderOp, seq: u64, left: &mut HashSet<Id>) -> State {
    let mut epoch = before.epoch;
    match op {
        // Only a new epoch moves the epoch, up and leaving room for later ones.
        FolderOp::NewEpoch { epoch: new } => {
            assert!(*new > before.epoch);
            assert!(*new <= 2_147_483_647 || new - before.epoch <= 64);
            epoch = *new;
            left.clear();
        }
        FolderOp::Revoke { device } => {
            left.insert(*device);
        }
        FolderOp::Grant { member } => {
            left.remove(&member.device);
        }
        FolderOp::Create { .. } => {}
    }
    let members = left_by(before.members.clone(), op, seq);
    State::of(members, epoch, !left.is_empty())
}

/// The members `op`, taken as entry `seq`, leaves, as this target writes it down itself.
fn left_by(mut members: Vec<Member>, op: &FolderOp, seq: u64) -> Vec<Member> {
    match op {
        FolderOp::Grant { member } => {
            assert!(!is_revoked(member), "a grant of a removal");
            match members.iter_mut().find(|m| m.device == member.device) {
                Some(held) => {
                    // A computer's keys never change under its id.
                    let old = (&held.identity, &held.wrap, held.access);
                    let new = (&member.identity, &member.wrap, member.access);
                    assert!(old == new, "new keys under an id");
                    *held = member.clone();
                }
                None => members.push(member.clone()),
            }
        }
        FolderOp::Revoke { device } => {
            let found = members.iter_mut().find(|m| m.device == *device);
            let member = found.filter(|m| !is_revoked(m));
            let member = member.expect("revoked one that was not listed");
            member.right = Held::Removed { until_seq: seq };
            member.not_after = None;
        }
        FolderOp::NewEpoch { .. } => {}
        FolderOp::Create { .. } => panic!("a second create"),
    }
    members
}

libfuzzer_sys::fuzz_target!(|input: (u8, Steps<Step>)| {
    let (from, steps) = input;
    // Few start full, which is slow. The set is who was revoked since the epoch began and not
    // granted again, by this target's own count.
    let (mut folder, next, mut left) = match from {
        252.. => (FULL.clone(), 402, HashSet::from([POOL.device(1).id])),
        _ => (START.clone(), 2, HashSet::<Id>::new()),
    };
    for (seq, step) in (next..).zip(steps.0) {
        let before = state(&folder);
        let ids: Vec<Id> = before.members.iter().map(|m| m.device).collect();
        let listed = before.members.iter().filter(|m| !is_revoked(m));
        let listed: Vec<Id> = listed.map(|m| m.device).collect();
        let odd = step.odd >= 224;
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
                    _ => Held::Removed { until_seq: seq },
                };
                let n = pick(n, &ids);
                let keys = keys.filter(|keys| *keys < 64).unwrap_or(n);
                let ends = ends.map(|at| if odd { at } else { at >> 11 });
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
        let epoch = match op {
            FolderOp::NewEpoch { epoch } => epoch,
            _ => before.epoch,
        };
        // One wrap for each new recipient, and a back link from the epoch before on a new epoch
        // alone.
        let from = matches!(op, FolderOp::NewEpoch { .. }).then_some(before.epoch);
        let due = clear(wraps(&folder, &op), from);
        let part = match step.clear.filter(|_| odd) {
            Some((wraps, from)) => clear(usize::from(wraps % 16), from),
            None => due.clone(),
        };
        let at = position(seq, epoch);
        let n = pick(step.by, &listed);
        let signed = POOL.sign(n, Op::Folder(op.clone()), &at, &part);
        let by = POOL.device(n).id;
        let signer = before.members.iter().find(|m| m.device == by);
        let own = signer.map_or(POOL.device(n).access, |m| m.access);
        let given = step.author.filter(|_| odd);
        let author = given.map_or(own, |n| POOL.device(n).access);
        if folder
            .apply(&signed, &at, &part, [seq as u8; 32], author)
            .is_err()
        {
            assert_eq!(before, state(&folder));
            continue;
        }
        let after = state(&folder);

        // An admin writes anything, the recovery key only grants and new epochs, and each sends
        // its own.
        let allowed = match signer.map(|m| m.right) {
            Some(Held::Admin) => true,
            Some(Held::Recover) => !matches!(op, FolderOp::Revoke { .. }),
            _ => false,
        };
        assert!(allowed, "taken from {:?}", signer.map(|m| m.right));
        // Its signature holds under the identity listed for its signer.
        let listed_as = signer.map(|m| &m.identity);
        assert_eq!(
            listed_as,
            Some(&POOL.device(n).identity),
            "signed by another"
        );
        assert_eq!(author, own);
        assert_eq!(part, due, "the clear part");

        assert_eq!(after, taken(&before, &op, seq, &mut left));

        // At most 400 listed, and 8 more that a recovery key grants or that are one: whoever else
        // gives a computer an ordinary place, one that was a recovery key too, finds it among the
        // 400.
        let count = after.members.iter().filter(|m| !is_revoked(m)).count();
        if let FolderOp::Grant { ref member } = op {
            let held = |m: &Member| {
                m.device == member.device && !is_revoked(m) && m.right != Held::Recover
            };
            let takes = member.right != Held::Recover && !before.members.iter().any(held);
            if takes && signer.map(|m| m.right) != Some(Held::Recover) {
                assert!(count <= 400, "a place past the 400");
            }
        }
        assert!(count <= 408);

        // A recovery key and a revoked computer have no end date, and no other's is past what the
        // relay holds.
        for m in &after.members {
            let ends = !matches!(m.right, Held::Recover | Held::Removed { .. });
            assert!(m.not_after.is_none() || ends);
            assert!(m.not_after <= Some(9_007_199_254_740_991));
        }
        // The folder had a recovery key and keeps one, as it does an admin with no end date, and no
        // id or key is listed twice.
        assert!(after.members.iter().any(|m| m.right == Held::Recover));
        let stays = |m: &Member| m.right == Held::Admin && m.not_after.is_none();
        assert!(after.members.iter().any(stays));
        let members = &after.members;
        assert!((1..members.len()).all(|at| members[..at].iter().all(|m| {
            let new = &members[at];
            m.device != new.device
                && m.identity != new.identity
                && m.wrap != new.wrap
                && m.access != new.access
        })));
    }
});
