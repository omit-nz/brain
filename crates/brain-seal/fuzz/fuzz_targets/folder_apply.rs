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
    Grant { n: u8, keys: u8, right: u8 },
    Revoke(u8),
    NewEpoch(u32),
}

#[derive(Debug, Arbitrary)]
struct Step {
    by: u8,
    /// Whose access key sent it, its signer's unless given.
    author: Option<u8>,
    kind: Kind,
    wraps: u8,
    from: Option<u32>,
}

fn member(n: u8, keys: u8, right: Held) -> Member {
    let of = POOL.device(keys);
    Member {
        device: POOL.device(n).id,
        computer: of.computer,
        identity: of.identity,
        wrap: of.wrap,
        access: of.access,
        right,
        not_after: None,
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

libfuzzer_sys::fuzz_target!(|steps: Vec<Step>| {
    let create = Op::Folder(FolderOp::Create {
        name: String::new(),
        members: vec![member(0, 0, Held::Admin), member(5, 5, Held::Recover)],
    });
    let (at, first) = (position(1, 1), clear(2, None));
    let signed = POOL.sign(0, create, &at, &first);
    let anchor = Anchor::Pinned([1; 32]);
    let mut folder = Folder::create(&signed, &at, &first, [1; 32], POOL.device(0).access, &anchor).unwrap();
    for (seq, step) in (2..).zip(steps.into_iter().take(32)) {
        let op = match step.kind {
            Kind::Grant { n, keys, right } => {
                let right = match right % 5 {
                    0 => Held::Read,
                    1 => Held::Write,
                    2 => Held::Admin,
                    3 => Held::Recover,
                    _ => Held::Removed { until_seq: seq },
                };
                FolderOp::Grant {
                    member: member(n, keys, right),
                }
            }
            Kind::Revoke(n) => FolderOp::Revoke {
                device: POOL.device(n).id,
            },
            Kind::NewEpoch(epoch) => FolderOp::NewEpoch { epoch },
        };
        let epoch = match op {
            FolderOp::NewEpoch { epoch } => epoch,
            _ => folder.epoch(),
        };
        let (at, part) = (position(seq, epoch), clear(step.wraps, step.from));
        let revokes = matches!(op, FolderOp::Revoke { .. });
        let signed = POOL.sign(step.by, Op::Folder(op), &at, &part);
        let before = (folder.members(), folder.epoch());
        let by = POOL.device(step.by).id;
        let right = before.0.iter().find(|m| m.device == by).map(|m| m.right);
        let allowed = match right {
            Some(Held::Admin) => true,
            Some(Held::Recover) => !revokes,
            _ => false,
        };
        let author = POOL.device(step.author.unwrap_or(step.by)).access;
        if folder.apply(&signed, &at, &part, [seq as u8; 32], author).is_err() {
            assert_eq!(before, (folder.members(), folder.epoch()));
        } else {
            assert!(allowed, "an operation by {right:?} was taken");
            assert_eq!(author, POOL.device(step.by).access);
        }
        assert!(folder.epoch() >= before.1);
        // A folder that had a recovery key keeps one, and no key is listed twice.
        let listed = folder.members();
        assert!(listed.iter().any(|m| m.right == Held::Recover));
        assert!(
            (1..listed.len())
                .all(|at| { listed[..at].iter().all(|m| m.access != listed[at].access) })
        );
    }
});
