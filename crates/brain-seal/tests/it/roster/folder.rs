//! A folder log: who may start it, who may change it and who may write it.

use brain_seal::{
    Act, ActorKind, Anchor, Canonical, Change, Changes, Clear, EpochKey, Folder, FolderOp, Held,
    Id, Member, Op, Payload, Refused, Role, Sealed, SignedChanges, SignedOp, Team, TeamOp,
    seal_payload,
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
            FolderOp::NewEpoch { epoch, .. } => (epoch, Some(self.folder.epoch())),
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

    /// The same, with the approval of the kit `kit`.
    fn send_with(&mut self, by: u8, kit: u8, op: FolderOp, wraps: usize) -> Result<(), Refused> {
        let mut e = self.entry(by, op, wraps);
        e.approve(&pc(kit));
        self.apply(&e)
    }

    /// A batch by `by`, as the next entry of the log.
    fn write(&self, by: u8) -> Result<(), Refused> {
        let e = self.entry(
            by,
            FolderOp::NewEpoch {
                epoch: 0,
                void_from: None,
            },
            0,
        );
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

/// The computer `n` that makes a folder, and the kit no folder is without.
fn made_by(n: u8) -> Vec<Member> {
    vec![member(n, Held::Admin), member(99, Held::Recover)]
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
fn a_create_by_a_computer_that_was_never_an_owners_is_not_taken() {
    let mut team = TeamLog::new();
    team.join(CY, &pc(3));
    let anchor = Anchor::Team(&team.team);
    let by_member = start(3, made_by(3), &anchor);
    assert_eq!(by_member.map(drop), Err(Refused::NotYet));
    let by_kit = start(99, made_by(1), &anchor);
    assert_eq!(by_kit.map(drop), Err(Refused::NotYet));
}

#[test]
fn an_unknown_signer_holds_the_log_until_the_team_is_read() {
    let mut team = TeamLog::new();
    let mine = || made_by(4);
    let held = start(4, mine(), &Anchor::Team(&team.team));
    assert_eq!(held.map(drop), Err(Refused::NotYet));
    team.join(ADA, &pc(4));
    assert!(start(4, mine(), &Anchor::Team(&team.team)).is_ok());
}

#[test]
fn a_demoted_owners_folder_still_opens_on_a_new_computer() {
    let mut team = TeamLog::two_owners();
    team.ok_with(&pc(1), &pc(99), change(role(BO, Role::Member)), 0);
    assert!(start(2, made_by(2), &Anchor::Team(&team.team)).is_ok());
    team.ok(&pc(1), change(remove(&pc(2))), 0);
    assert!(start(2, made_by(2), &Anchor::Team(&team.team)).is_ok());
}

/// The kit a folder names is the one that approves in it for good, so it is one the team had.
#[test]
fn a_create_is_held_until_its_kit_is_one_the_team_has_held() {
    let mut team = TeamLog::new();
    let anchor = Anchor::Team(&team.team);
    let with = |kit: Member| vec![member(1, Held::Admin), kit];
    let unknown = start(1, with(member(98, Held::Recover)), &anchor);
    assert_eq!(unknown.map(drop), Err(Refused::NotYet));
    let mut other_keys = member(99, Held::Recover);
    other_keys.identity = pc(98).device.identity;
    let other = start(1, with(other_keys), &anchor);
    assert_eq!(other.map(drop), Err(Refused::NotYet));
    let new_kit = change(kit(&pc(98)));
    team.ok_with(&pc(1), &pc(99), new_kit, 1);
    for held in [98, 99] {
        let made = start(
            1,
            with(member(held, Held::Recover)),
            &Anchor::Team(&team.team),
        );
        assert!(made.is_ok(), "{held}");
    }
}

#[test]
fn a_folder_lists_one_kit_that_never_ends() {
    let anchor = Anchor::Pinned(hash_of(LOG, 1));
    let mut ends = member(99, Held::Recover);
    ends.not_after = Some(10);
    let kits = [
        vec![],
        vec![member(98, Held::Recover), member(99, Held::Recover)],
        vec![ends.clone()],
    ];
    for kits in kits {
        let listed = [vec![member(1, Held::Admin)], kits].concat();
        assert_eq!(start(1, listed, &anchor).map(drop), rule("recovery key"));
    }
    let mut log = FolderLog::new();
    let ends = FolderOp::Grant { member: ends };
    assert_eq!(log.send_with(1, 99, ends, 0), rule("recovery key"));
}

#[test]
fn a_folder_admin_is_not_lowered_without_the_kit() {
    let mut ends = member(4, Held::Admin);
    ends.not_after = Some(10);
    let ops = [
        (revoke(4), 0),
        (grant(4, Held::Write), 0),
        (FolderOp::Grant { member: ends }, 0),
        (grant(98, Held::Recover), 1),
    ];
    for (op, wraps) in ops {
        let mut log = FolderLog::new();
        log.send(1, grant(4, Held::Admin), 1).unwrap();
        assert_eq!(log.send(1, op.clone(), wraps), rule("kit approval"));
        assert_eq!(log.send_with(1, 4, op.clone(), wraps), rule("approver"));
        log.send_with(1, 99, op, wraps).unwrap();
    }
    // What lowers no admin takes no approval.
    let mut log = FolderLog::new();
    assert_eq!(log.send_with(1, 99, revoke(2), 0), rule("approver"));
    log.send(1, revoke(2), 0).unwrap();
}

/// A partner holds no team log: the folder's own kit is all either needs to judge an approval.
#[test]
fn a_partner_judges_an_approval_alike() {
    let team = TeamLog::new().team;
    let e = entry(LOG, 1, 1, &pc(1), create_op(members()), clear(4, None));
    let take = |anchor: &Anchor| {
        let folder = Folder::create(&e.op, &e.position, &e.clear, e.hash, anchor).unwrap();
        let mut log = FolderLog { folder, seq: 1 };
        let mut said = vec![
            log.send(1, grant(4, Held::Admin), 1),
            log.send(4, revoke(1), 0),
            log.send_with(4, 98, grant(98, Held::Recover), 1),
            log.send_with(4, 99, grant(98, Held::Recover), 1),
            log.send_with(4, 99, revoke(1), 0),
            log.send_with(4, 98, revoke(1), 0),
        ];
        let void = FolderOp::NewEpoch {
            epoch: 2,
            void_from: Some(6),
        };
        said.push(log.send_with(1, 98, void, 5));
        (said, log.folder.members(), log.folder.epoch())
    };
    let owner = take(&Anchor::Team(&team));
    assert_eq!(owner, take(&Anchor::Pinned(e.hash)));
    let expected = [
        Ok(()),
        rule("kit approval"),
        rule("approver"),
        Ok(()),
        rule("approver"),
        Ok(()),
        Ok(()),
    ];
    assert_eq!(owner.0, expected);
    let rights: Vec<_> = owner.1.iter().map(|m| m.right).collect();
    let gone = Held::Removed { until_seq: 5 };
    let left = [
        Held::Admin,
        Held::Write,
        Held::Read,
        gone,
        Held::Admin,
        Held::Recover,
    ];
    assert_eq!((rights, owner.2), (left.into(), 2));
}

#[test]
fn a_create_must_list_its_signer_as_the_team_knows_it() {
    let team = TeamLog::new().team;
    let anchor = Anchor::Team(&team);
    let without = start(1, made_by(2), &anchor);
    assert_eq!(without.map(drop), rule("creator"));
    let reader = start(
        1,
        vec![member(1, Held::Read), member(99, Held::Recover)],
        &anchor,
    );
    assert_eq!(reader.map(drop), rule("creator"));
    let mut other_keys = member(1, Held::Admin);
    other_keys.identity = pc(5).device.identity;
    let other = start(1, vec![other_keys, member(99, Held::Recover)], &anchor);
    assert_eq!(other.map(drop), rule("creator"));
}

#[test]
fn a_create_is_checked_like_any_entry() {
    let team: Team = TeamLog::new().team;
    let anchor = Anchor::Team(&team);
    let twice = start(1, [made_by(1), made_by(1)[..1].into()].concat(), &anchor);
    assert_eq!(twice.map(drop), rule("listed"));
    let mut gone = member(2, Held::Removed { until_seq: 1 });
    let removed = start(1, [made_by(1), vec![gone.clone()]].concat(), &anchor);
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
    let mut many = made_by(1);
    for n in 101..200 {
        many.push(member(n, Held::Read));
    }
    let refused = start(1, many, &Anchor::Team(&team));
    assert_eq!(refused.map(drop), rule("full"));
}

/// With real keys and wraps, so the size is what a relay would be sent.
#[test]
fn a_create_of_a_hundred_members_fits_one_entry() {
    let mut many = made_by(1);
    for n in 101..199 {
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
    let bad = FolderOp::Grant {
        member: {
            let mut bad = member(4, Held::Read);
            bad.wrap.0.fill(0xff);
            bad
        },
    };
    assert_eq!(log.send(1, bad, 1), rule("wrap key"));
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
    let team_op = Op::Team(TeamOp::NewEpoch {
        epoch: 2,
        void_from: None,
    });
    let team_op = entry(LOG, log.seq + 1, 2, &pc(1), team_op, clear(5, Some(1)));
    assert_eq!(log.apply(&team_op), rule("kind"));

    let elsewhere = log.entry(1, grant(4, Held::Read), 1);
    log.seq += 1;
    let mut moved = log.entry(1, grant(4, Held::Read), 1);
    moved.op = SignedOp::clone(&elsewhere.op);
    assert_eq!(log.apply(&moved), rule("signature"));

    assert_eq!(log.send(1, grant(4, Held::Read), 0), rule("wraps"));
    assert_eq!(log.send(1, grant(2, Held::Admin), 1), rule("wraps"));
    let epoch = |epoch| FolderOp::NewEpoch {
        epoch,
        void_from: None,
    };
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
    let epoch = FolderOp::NewEpoch {
        epoch: 2,
        void_from: None,
    };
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
    log.send(
        99,
        FolderOp::NewEpoch {
            epoch: 7,
            void_from: None,
        },
        5,
    )
    .unwrap();
    assert_eq!(log.folder.epoch(), 7);
    // The kit before goes with the grant of the new one.
    log.send_with(1, 99, grant(98, Held::Recover), 1).unwrap();
    let right = |n: u8| {
        let members = log.folder.members();
        members.iter().find(|m| m.device == [n; 16]).unwrap().right
    };
    assert_eq!(right(98), Held::Recover);
    assert_eq!(right(99), Held::Removed { until_seq: 4 });
    assert_eq!(log.send(99, grant(5, Held::Read), 1), rule("unlisted"));
    assert_eq!(
        log.send_with(1, 98, grant(2, Held::Recover), 0),
        rule("recovery key")
    );
}

#[test]
fn an_epoch_of_a_folder_cannot_overflow() {
    let mut log = FolderLog::new();
    let last = FolderOp::NewEpoch {
        epoch: u32::MAX,
        void_from: None,
    };
    log.send(1, last.clone(), 4).unwrap();
    assert_eq!(log.send(1, last, 4), rule("epoch"));
}

#[test]
fn a_batch_under_another_epoch_or_with_a_clear_part_is_refused() {
    let log = FolderLog::new();
    let e = log.entry(
        2,
        FolderOp::NewEpoch {
            epoch: 2,
            void_from: None,
        },
        0,
    );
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

#[test]
fn a_create_is_entry_one_of_its_own_team_with_the_teams_keys() {
    let team = TeamLog::new().team;
    let anchor = Anchor::Team(&team);
    for copy in 0..2 {
        let mut mine = member(1, Held::Admin);
        match copy {
            0 => mine.wrap = pc(5).device.wrap,
            _ => mine.access = pc(5).device.access,
        }
        let made = start(1, vec![mine, member(99, Held::Recover)], &anchor);
        assert_eq!(made.map(drop), rule("creator"), "{copy}");
    }
    let good = entry(LOG, 1, 1, &pc(1), create_op(members()), clear(4, None));
    for (seq, prev, org) in [(2, [0; 32], ORG), (1, [1; 32], ORG), (1, [0; 32], [9; 16])] {
        let mut at = good.position;
        (at.seq, at.prev, at.org) = (seq, prev, org);
        let signed = SignedOp::new(good.op.op.clone(), good.op.by, &pc(1).key, &at, &good.clear);
        let made = Folder::create(&signed, &at, &good.clear, good.hash, &anchor);
        assert_eq!(made.map(drop), rule("position"));
    }
}

#[test]
fn a_batch_signed_by_another_key_or_out_of_its_place_is_refused() {
    let log = FolderLog::new();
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
    let at = log
        .entry(
            2,
            FolderOp::NewEpoch {
                epoch: 2,
                void_from: None,
            },
            0,
        )
        .position;
    let at = brain_seal::Position { epoch: 1, ..at };
    let none = Clear::default();
    let sign = |by: u8, at| SignedChanges::new(changes.clone(), &pc(by).key, at, &none);
    let check = |signed: &SignedChanges, at| log.folder.verify_changes(signed, at, &none);
    assert_eq!(check(&sign(2, &at), &at), Ok(()));
    assert_eq!(check(&sign(1, &at), &at), rule("signature"));
    for half in [0, 1] {
        let mut broken = sign(2, &at);
        match half {
            0 => broken.signature.ed25519[0] ^= 1,
            _ => broken.signature.ml_dsa[0] ^= 1,
        }
        assert_eq!(check(&broken, &at), rule("signature"));
    }
    let taken = brain_seal::Position { seq: 1, ..at };
    assert_eq!(check(&sign(2, &taken), &taken), rule("position"));
    let elsewhere = brain_seal::Position { log: [8; 16], ..at };
    assert_eq!(check(&sign(2, &elsewhere), &elsewhere), rule("position"));
}

#[test]
fn a_revoke_ends_an_end_date_and_keeps_the_revoked_keys_taken() {
    let mut log = FolderLog::new();
    let mut partner = member(4, Held::Write);
    partner.not_after = Some(10);
    log.send(1, FolderOp::Grant { member: partner }, 1).unwrap();
    assert_eq!(log.folder.access_list()[4].not_after, Some(10));
    log.send(1, revoke(4), 0).unwrap();
    assert_eq!(log.folder.access_list()[4].not_after, None);
    for copy in 0..3 {
        let mut thief = member(5, Held::Read);
        match copy {
            0 => thief.identity = pc(4).device.identity,
            1 => thief.wrap = pc(4).device.wrap,
            _ => thief.access = pc(4).device.access,
        }
        let grant = FolderOp::Grant { member: thief };
        assert_eq!(log.send(1, grant, 1), rule("listed"), "{copy}");
    }
    for copy in 0..2 {
        let mut changed = member(4, Held::Read);
        match copy {
            0 => changed.wrap = pc(6).device.wrap,
            _ => changed.access = pc(6).device.access,
        }
        let grant = FolderOp::Grant { member: changed };
        assert_eq!(log.send(1, grant, 1), rule("listed"), "{copy}");
    }
}

#[test]
fn a_folder_entry_keeps_its_epoch_and_back_link_whatever_it_does() {
    let mut log = FolderLog::new();
    for op in [grant(4, Held::Read), revoke(3)] {
        let wraps = usize::from(matches!(op, FolderOp::Grant { .. }));
        let body = Op::Folder(op.clone());
        let late = entry(LOG, log.seq + 1, 2, &pc(1), body, clear(wraps, None));
        assert_eq!(log.apply(&late), rule("epoch"));
        let body = Op::Folder(op);
        let linked = entry(LOG, log.seq + 1, 1, &pc(1), body, clear(wraps, Some(1)));
        assert_eq!(log.apply(&linked), rule("back link"));
    }
    for from in [None, Some(0)] {
        let body = Op::Folder(FolderOp::NewEpoch {
            epoch: 2,
            void_from: None,
        });
        let e = entry(LOG, log.seq + 1, 2, &pc(1), body, clear(4, from));
        assert_eq!(log.apply(&e), rule("back link"));
    }
    let mut broken = log.entry(1, revoke(3), 0);
    broken.op.signature.ml_dsa[0] ^= 1;
    assert_eq!(log.apply(&broken), rule("signature"));
}

/// The kit stays, so a folder without an admin can still be given one.
#[test]
fn a_folder_with_no_admin_left_is_given_one_by_the_kit() {
    let mut log = FolderLog::new();
    log.send_with(1, 99, revoke(1), 0).unwrap();
    log.send(99, grant(4, Held::Admin), 1).unwrap();
    log.send(4, revoke(2), 0).unwrap();
}

#[test]
fn a_folder_lists_no_more_than_it_can_rotate_for() {
    let mut log = FolderLog::new();
    let many = |n: u16| {
        let tag = n.to_be_bytes();
        let mut new = member(5, Held::Read);
        new.device[..2].copy_from_slice(&tag);
        new.identity.ed25519[..2].copy_from_slice(&tag);
        new.wrap.0[1184..1186].copy_from_slice(&tag);
        new.access[..2].copy_from_slice(&tag);
        FolderOp::Grant { member: new }
    };
    // Four are listed already.
    for n in 0..396 {
        log.send(1, many(1000 + n), 1).unwrap();
    }
    assert_eq!(log.send(1, many(2000), 1), rule("full"));
    // The kit's own grant is never the one too many.
    log.send(99, grant(6, Held::Read), 1).unwrap();
    log.send(1, revoke(6), 0).unwrap();
    log.send(1, revoke(3), 0).unwrap();
    log.send(1, many(2000), 1).unwrap();
}

/// One added, never vouched for and removed must not stay trusted to make folders.
#[test]
fn a_computer_never_confirmed_makes_no_folder() {
    let mut team = TeamLog::new();
    team.ok(&pc(1), change(add(ADA, &pc(4))), 1);
    let made = |team: &TeamLog| start(4, made_by(4), &Anchor::Team(&team.team)).map(drop);
    assert_eq!(made(&team), Err(Refused::NotYet));
    team.ok(&pc(1), change(remove(&pc(4))), 0);
    assert_eq!(made(&team), Err(Refused::NotYet));
}
