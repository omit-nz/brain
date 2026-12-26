#![no_main]

use std::sync::LazyLock;

use arbitrary::Arbitrary;
use brain_seal::{Anchor, Folder, FolderOp, Held, Member, Op, Position};

#[path = "../pool.rs"]
mod pool;

use pool::{ORG, Pool, clear};

const LOG: [u8; 16] = [3; 16];

static POOL: LazyLock<Pool> = LazyLock::new(Pool::new);

#[derive(Debug, Arbitrary)]
enum Kind {
    /// `keys` are those of `n` unless given.
    Grant {
        n: u8,
        keys: Option<u8>,
        right: u8,
        ends: bool,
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
}

fn member(n: u8, keys: u8, right: Held, not_after: Option<u64>) -> Member {
    let of = POOL.device(keys);
    Member {
        device: POOL.device(n).id,
        computer: of.computer,
        identity: of.identity,
        wrap: of.wrap,
        access: of.access,
        right,
        not_after,
    }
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

/// The wraps an operation asks for: one for each new recipient.
fn wraps(folder: &Folder, op: &FolderOp) -> usize {
    let members = folder.members();
    let mut listed = members
        .iter()
        .filter(|m| !matches!(m.right, Held::Removed { .. }));
    match op {
        FolderOp::Grant { member } => usize::from(!listed.any(|m| m.device == member.device)),
        FolderOp::NewEpoch { .. } => listed.count(),
        _ => 0,
    }
}

type State = (Vec<Member>, u32, bool);

fn state(folder: &Folder) -> State {
    (folder.members(), folder.epoch(), folder.left_in_epoch())
}

libfuzzer_sys::fuzz_target!(|steps: Vec<Step>| {
    let create = Op::Folder(FolderOp::Create {
        name: String::new(),
        members: vec![
            member(0, 0, Held::Admin, None),
            member(5, 5, Held::Recover, None),
        ],
    });
    let (at, first) = (position(1, 1), clear(2, None));
    let signed = POOL.sign(0, create, &at, &first);
    let anchor = Anchor::Pinned([1; 32]);
    let mut folder = Folder::create(
        &signed,
        &at,
        &first,
        [1; 32],
        POOL.device(0).access,
        &anchor,
    )
    .unwrap();
    for (seq, step) in (2..).zip(steps.into_iter().take(32)) {
        let op = match step.kind {
            Kind::Grant {
                n,
                keys,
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
                FolderOp::Grant {
                    member: member(n, keys.unwrap_or(n), right, ends.then_some(1)),
                }
            }
            Kind::Revoke(n) => FolderOp::Revoke {
                device: POOL.device(n).id,
            },
            Kind::NewEpoch(epoch) => FolderOp::NewEpoch {
                epoch: epoch.unwrap_or(folder.epoch().saturating_add(1)),
            },
        };
        let epoch = match op {
            FolderOp::NewEpoch { epoch } => epoch,
            _ => folder.epoch(),
        };
        let part = match step.clear {
            Some((wraps, from)) => clear(usize::from(wraps % 16), from),
            None => {
                let from = matches!(op, FolderOp::NewEpoch { .. }).then(|| folder.epoch());
                clear(wraps(&folder, &op), from)
            }
        };
        let at = position(seq, epoch);
        let revokes = matches!(op, FolderOp::Revoke { .. });
        let signed = POOL.sign(step.by, Op::Folder(op), &at, &part);
        let before = state(&folder);
        let by = POOL.device(step.by).id;
        let right = before.0.iter().find(|m| m.device == by).map(|m| m.right);
        let allowed = match right {
            Some(Held::Admin) => true,
            Some(Held::Recover) => !revokes,
            _ => false,
        };
        let author = POOL.device(step.author.unwrap_or(step.by)).access;
        if folder
            .apply(&signed, &at, &part, [seq as u8; 32], author)
            .is_err()
        {
            assert_eq!(before, state(&folder));
        } else {
            assert!(allowed, "an operation by {right:?} was taken");
            assert_eq!(author, POOL.device(step.by).access);
        }
        assert!(folder.epoch() >= before.1);
        // A folder that had a recovery key keeps one, as it does an admin with no end date, and no
        // id or key is listed twice.
        let listed = folder.members();
        assert!(listed.iter().any(|m| m.right == Held::Recover));
        assert!(
            listed
                .iter()
                .any(|m| m.right == Held::Admin && m.not_after.is_none())
        );
        assert!((1..listed.len()).all(|at| listed[..at].iter().all(|m| {
            let new = &listed[at];
            m.device != new.device
                && m.identity != new.identity
                && m.wrap != new.wrap
                && m.access != new.access
        })));
    }
});
