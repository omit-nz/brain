//! A folder log: who may start it, who may change it and who may write it.

use brain_seal::{
    Act, ActorKind, Anchor, Canonical, Change, Changes, Clear, EpochKey, Folder, FolderOp, Held,
    Id, Member, Op, Payload, Refused, Sealed, SignedChanges, SignedOp, Team, TeamOp, seal_payload,
};

use super::support::*;

const LOG: Id = [0xf0; 16];

fn member(n: u8, right: Held) -> Member {
    let device = pc(n).device;
    Member {
        device: device.id,
        computer: device.computer,
        identity: device.identity,
        wrap: device.wrap,
        access: device.access,
        right,
        not_after: None,
    }
}

fn create_op(members: Vec<Member>) -> Op {
    Op::Folder(FolderOp::Create {
        name: "notes".into(),
        members,
    })
}

/// Computer 1 is the admin who made it, 2 writes, 3 reads and 99 is the recovery kit.
fn members() -> Vec<Member> {
    [
        (1, Held::Admin),
        (2, Held::Write),
        (3, Held::Read),
        (99, Held::Recover),
    ]
    .map(|(n, right)| member(n, right))
    .into()
}

fn start(by: u8, members: Vec<Member>, anchor: &Anchor) -> Result<Folder, Refused> {
    let wraps = members.len();
    let e = entry(LOG, 1, 1, &pc(by), create_op(members), clear(wraps, None));
    Folder::create(&e.op, &e.position, &e.clear, e.hash, anchor)
}

struct FolderLog {
    folder: Folder,
    seq: u64,
}

impl FolderLog {
    fn new() -> FolderLog {
        let team = TeamLog::new().team;
        let folder = start(1, members(), &Anchor::Team(&team)).expect("a create");
        FolderLog { folder, seq: 1 }
    }

    fn entry(&self, by: u8, op: FolderOp, wraps: usize) -> Entry {
        let (epoch, back) = match op {
            FolderOp::NewEpoch { epoch } => (epoch, Some(self.folder.epoch())),
            _ => (self.folder.epoch(), None),
        };
        let op = Op::Folder(op);
        entry(LOG, self.seq + 1, epoch, &pc(by), op, clear(wraps, back))
    }

    fn apply(&mut self, e: &Entry) -> Result<(), Refused> {
        self.seq += 1;
        self.folder.apply(&e.op, &e.position, &e.clear, e.hash)
    }

    fn send(&mut self, by: u8, op: FolderOp, wraps: usize) -> Result<(), Refused> {
        let e = self.entry(by, op, wraps);
        self.apply(&e)
    }

    /// A batch by `by`, as the next entry of the log.
    fn write(&self, by: u8) -> Result<(), Refused> {
        let e = self.entry(by, FolderOp::NewEpoch { epoch: 0 }, 0);
        let mut position = e.position;
        position.epoch = self.folder.epoch();
        let changes = Changes {
            device: pc(by).device.id,
            at_ms: 1,
            changes: vec![Change {
                actor: ActorKind::Agent,
                act: Act::Delete {
                    file: [1; 16],
                    base: 1,
                },
            }],
        };
        let signed = SignedChanges::new(changes, &pc(by).key, &position, &Clear::default());
        self.folder
            .verify_changes(&signed, &position, &Clear::default())
    }
}

fn grant(n: u8, right: Held) -> FolderOp {
    FolderOp::Grant {
        member: member(n, right),
    }
}

fn revoke(n: u8) -> FolderOp {
    FolderOp::Revoke {
        device: pc(n).device.id,
    }
}

fn rule(name: &'static str) -> Result<(), Refused> {
    Err(Refused::Rule(name))
}

#[test]
fn a_create_names_the_folder_and_lists_its_computers() {
    let log = FolderLog::new();
    assert_eq!(
        (log.folder.log(), log.folder.name(), log.folder.epoch()),
        (LOG, "notes", 1)
    );
    assert_eq!(log.folder.members(), members());
    let rights: Vec<_> = log.folder.access_list().iter().map(|l| l.right).collect();
    assert_eq!(
        rights,
        [Held::Admin, Held::Write, Held::Read, Held::Recover]
    );
}

#[test]
fn a_create_by_a_computer_that_was_never_an_owners_is_refused() {
    let mut team = TeamLog::new();
    team.join(CY, &pc(3));
    let anchor = Anchor::Team(&team.team);
    let by_member = start(3, vec![member(3, Held::Admin)], &anchor);
    assert_eq!(by_member.map(drop), rule("not an owner"));
    let by_kit = start(99, vec![member(99, Held::Admin)], &anchor);
    assert_eq!(by_kit.map(drop), rule("not an owner"));
}

#[test]
fn an_unknown_signer_holds_the_log_until_the_team_is_read() {
    let mut team = TeamLog::new();
    let mine = || vec![member(4, Held::Admin)];
    let held = start(4, mine(), &Anchor::Team(&team.team));
    assert_eq!(held.map(drop), Err(Refused::NotYet));
    team.join(ADA, &pc(4));
    assert!(start(4, mine(), &Anchor::Team(&team.team)).is_ok());
}

#[test]
fn a_demoted_owners_folder_still_opens_on_a_new_computer() {
    let mut team = TeamLog::two_owners();
    let asked = team.ok(
        &pc(1),
        TeamOp::Propose {
            ops: vec![role(BO, brain_seal::Role::Member)],
        },
        0,
    );
    team.ok(
        &pc(99),
        TeamOp::Approve {
            proposals: vec![asked],
        },
        0,
    );
    let theirs = vec![member(2, Held::Admin)];
    assert!(start(2, theirs, &Anchor::Team(&team.team)).is_ok());
    team.ok(&pc(1), change(remove(&pc(2))), 0);
    assert!(start(2, vec![member(2, Held::Admin)], &Anchor::Team(&team.team)).is_ok());
}

#[test]
fn a_create_must_list_its_signer_as_the_team_knows_it() {
    let team = TeamLog::new().team;
    let anchor = Anchor::Team(&team);
    let without = start(1, vec![member(2, Held::Admin)], &anchor);
    assert_eq!(without.map(drop), rule("creator"));
    let reader = start(1, vec![member(1, Held::Read)], &anchor);
    assert_eq!(reader.map(drop), rule("creator"));
    let mut other_keys = member(1, Held::Admin);
    other_keys.identity = pc(5).device.identity;
    let other = start(1, vec![other_keys], &anchor);
    assert_eq!(other.map(drop), rule("creator"));
}

#[test]
fn a_create_is_checked_like_any_entry() {
    let team: Team = TeamLog::new().team;
    let anchor = Anchor::Team(&team);
    let twice = start(1, vec![member(1, Held::Admin); 2], &anchor);
    assert_eq!(twice.map(drop), rule("listed"));
    let mut gone = member(2, Held::Removed { until_seq: 1 });
    let removed = start(1, vec![member(1, Held::Admin), gone.clone()], &anchor);
    assert_eq!(removed.map(drop), rule("right"));
    gone.right = Held::Read;

    let good = entry(LOG, 1, 1, &pc(1), create_op(members()), clear(4, None));
    let take = |e: &Entry, anchor: &Anchor| {
        Folder::create(&e.op, &e.position, &e.clear, e.hash, anchor).map(drop)
    };
    let few = entry(LOG, 1, 1, &pc(1), create_op(members()), clear(3, None));
    assert_eq!(take(&few, &anchor), rule("wraps"));
    let late = entry(LOG, 1, 2, &pc(1), create_op(members()), clear(4, None));
    assert_eq!(take(&late, &anchor), rule("epoch"));
    let in_team_log = entry(ORG, 1, 1, &pc(1), create_op(members()), clear(4, None));
    assert_eq!(take(&in_team_log, &anchor), rule("position"));
    let mut forged = good.clone();
    forged.op.signature.ed25519[0] ^= 1;
    assert_eq!(take(&forged, &anchor), rule("signature"));
    let team_op = genesis(&pc(1), &pc(99));
    assert_eq!(take(&team_op, &anchor), rule("kind"));
    // A partner holds no team log and trusts the first entry by its hash.
    assert_eq!(take(&good, &Anchor::Pinned(good.hash)), Ok(()));
    assert_eq!(take(&good, &Anchor::Pinned([9; 32])), rule("pinned"));
}

#[test]
fn a_create_of_a_hundred_and_one_members_is_refused() {
    let team = TeamLog::new().team;
    let mut many = vec![member(1, Held::Admin)];
    for n in 100..200 {
        many.push(member(n, Held::Read));
    }
    let refused = start(1, many, &Anchor::Team(&team));
    assert_eq!(refused.map(drop), rule("full"));
}

/// With real keys and wraps, so the size is what a relay would be sent.
#[test]
fn a_create_of_a_hundred_members_fits_one_entry() {
    let mut many = vec![member(1, Held::Admin)];
    for n in 101..200 {
        many.push(member(n, Held::Write));
    }
    let team = TeamLog::new().team;
    let key = EpochKey::random();
    let to: Vec<_> = many.iter().map(|m| m.wrap.clone()).collect();
    let clear = Clear::new(ORG, LOG, 1, &key, None, &to).unwrap();
    let e = entry(LOG, 1, 1, &pc(1), create_op(many), clear.clone());
    assert!(Folder::create(&e.op, &e.position, &clear, e.hash, &Anchor::Team(&team)).is_ok());
    let sealed = seal_payload(&key, &[0; 256], &Sealed::Op(e.op).to_bytes());
    let bytes = Payload { clear, sealed }.to_bytes().len();
    assert!(bytes < 524_288, "{bytes}");
}

#[test]
fn an_operation_the_folder_does_not_authorise_is_refused() {
    let mut log = FolderLog::new();
    for by in [2, 3] {
        assert_eq!(log.send(by, grant(4, Held::Read), 1), rule("not an admin"));
    }
    assert_eq!(log.send(4, grant(4, Held::Read), 1), rule("unlisted"));
    assert_eq!(log.send(99, revoke(3), 0), rule("recovery key"));
    assert_eq!(log.send(1, revoke(99), 0), rule("recovery key"));
    assert_eq!(log.send(1, grant(99, Held::Read), 0), rule("recovery key"));
    assert_eq!(log.send(1, revoke(4), 0), rule("unknown computer"));

    let mut swapped = member(2, Held::Admin);
    swapped.identity = pc(4).device.identity;
    let swapped = FolderOp::Grant { member: swapped };
    assert_eq!(log.send(1, swapped, 0), rule("listed"));
    let mut copied = member(4, Held::Read);
    copied.access = pc(2).device.access;
    let copied = FolderOp::Grant { member: copied };
    assert_eq!(log.send(1, copied, 1), rule("listed"));
    let removed = grant(4, Held::Removed { until_seq: 1 });
    assert_eq!(log.send(1, removed, 1), rule("right"));

    let second = create_op(members());
    let second = entry(LOG, log.seq + 1, 1, &pc(1), second, clear(4, None));
    assert_eq!(log.apply(&second), rule("genesis"));
    let team_op = Op::Team(TeamOp::NewEpoch { epoch: 2 });
    let team_op = entry(LOG, log.seq + 1, 2, &pc(1), team_op, clear(5, Some(1)));
    assert_eq!(log.apply(&team_op), rule("kind"));

    let elsewhere = log.entry(1, grant(4, Held::Read), 1);
    log.seq += 1;
    let mut moved = log.entry(1, grant(4, Held::Read), 1);
    moved.op = SignedOp::clone(&elsewhere.op);
    assert_eq!(log.apply(&moved), rule("signature"));

    assert_eq!(log.send(1, grant(4, Held::Read), 0), rule("wraps"));
    assert_eq!(log.send(1, grant(2, Held::Admin), 1), rule("wraps"));
    let epoch = |epoch| FolderOp::NewEpoch { epoch };
    assert_eq!(log.send(1, epoch(1), 4), rule("epoch"));
    assert_eq!(log.send(1, epoch(2), 3), rule("wraps"));
    assert_eq!(log.folder.members(), members());
}

#[test]
fn an_entry_after_the_revoke_in_log_order_is_refused_and_one_before_it_stands() {
    let mut log = FolderLog::new();
    assert_eq!(log.write(2), Ok(()));
    log.send(1, revoke(2), 0).unwrap();
    assert_eq!(log.write(2), rule("unlisted"));
    let listed = log.folder.access_list()[1];
    assert_eq!(listed.right, Held::Removed { until_seq: 2 });
    assert_eq!(log.send(2, grant(4, Held::Read), 1), rule("unlisted"));
    assert_eq!(log.send(1, revoke(2), 0), rule("unknown computer"));
}

#[test]
fn a_computer_revoked_from_a_folder_can_be_granted_again() {
    let mut log = FolderLog::new();
    log.send(1, revoke(2), 0).unwrap();
    let epoch = FolderOp::NewEpoch { epoch: 2 };
    log.send(1, epoch, 3).unwrap();
    log.send(1, grant(2, Held::Write), 1).unwrap();
    assert_eq!(log.write(2), Ok(()));
}

#[test]
fn a_grant_raises_and_lowers_a_right() {
    let mut log = FolderLog::new();
    assert_eq!(log.write(3), rule("not a writer"));
    log.send(1, grant(3, Held::Write), 0).unwrap();
    assert_eq!(log.write(3), Ok(()));
    log.send(1, grant(3, Held::Read), 0).unwrap();
    assert_eq!(log.write(3), rule("not a writer"));
    assert_eq!(log.write(99), rule("not a writer"));
}

#[test]
fn the_recovery_kit_grants_and_rotates_and_is_replaced_not_removed() {
    let mut log = FolderLog::new();
    log.send(99, grant(4, Held::Admin), 1).unwrap();
    log.send(99, FolderOp::NewEpoch { epoch: 7 }, 5).unwrap();
    log.send(1, grant(98, Held::Recover), 1).unwrap();
    log.send(1, revoke(99), 0).unwrap();
    assert_eq!(log.folder.epoch(), 7);
}

#[test]
fn an_epoch_of_a_folder_cannot_overflow() {
    let mut log = FolderLog::new();
    let last = FolderOp::NewEpoch { epoch: u32::MAX };
    log.send(1, last.clone(), 4).unwrap();
    assert_eq!(log.send(1, last, 4), rule("epoch"));
}

#[test]
fn a_batch_under_another_epoch_or_with_a_clear_part_is_refused() {
    let log = FolderLog::new();
    let e = log.entry(2, FolderOp::NewEpoch { epoch: 2 }, 0);
    let changes = Changes {
        device: pc(2).device.id,
        at_ms: 1,
        changes: vec![Change {
            actor: ActorKind::Agent,
            act: Act::Delete {
                file: [1; 16],
                base: 1,
            },
        }],
    };
    let check = |epoch, clear: Clear| {
        let mut position = e.position;
        position.epoch = epoch;
        let signed = SignedChanges::new(changes.clone(), &pc(2).key, &position, &clear);
        log.folder.verify_changes(&signed, &position, &clear)
    };
    assert_eq!(check(2, Clear::default()), rule("epoch"));
    assert_eq!(check(1, clear(1, None)), rule("wraps"));
    assert_eq!(check(1, Clear::default()), Ok(()));
}
