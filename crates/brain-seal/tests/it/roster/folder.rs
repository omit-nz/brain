//! A folder log: who may start it, who may change it and who may write it.

use brain_seal::{
    Anchor, Canonical, Clear, EpochKey, Folder, FolderOp, Held, Id, Member, Op, Payload, Position,
    Refused, Sealed, SignedChanges, SignedOp, Team, TeamOp, seal_payload,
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
    Folder::create(&e.op, &e.position, &e.clear, e.hash, e.author, anchor)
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
        self.folder
            .apply(&e.op, &e.position, &e.clear, e.hash, e.author)
    }

    fn send(&mut self, by: u8, op: FolderOp, wraps: usize) -> Result<(), Refused> {
        let e = self.entry(by, op, wraps);
        self.apply(&e)
    }

    /// Where the next entry of the log sits, in the folder's epoch.
    fn next_position(&self) -> Position {
        Position {
            org: ORG,
            log: LOG,
            seq: self.seq + 1,
            prev: hash_of(LOG, self.seq),
            epoch: self.folder.epoch(),
        }
    }

    /// A batch by `by`, as the next entry of the log.
    fn write(&self, by: u8) -> Result<(), Refused> {
        self.write_sent_by(by, by)
    }

    /// The same, in an entry the access key of `author` signed.
    fn write_sent_by(&self, by: u8, author: u8) -> Result<(), Refused> {
        let author = pc(author).device.access;
        let position = self.next_position();
        let signed = SignedChanges::new(batch(by), &pc(by).key, &position, &Clear::default());
        self.folder
            .verify_changes(&signed, &position, &Clear::default(), author)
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
fn a_create_by_a_computer_that_was_never_an_owners_is_not_taken() {
    let mut team = TeamLog::new();
    team.join(CY, &pc(3));
    let anchor = Anchor::Team(&team.team);
    let by_member = start(3, vec![member(3, Held::Admin)], &anchor);
    assert_eq!(by_member.map(drop), Err(Refused::NotYet));
    let by_kit = start(99, vec![member(99, Held::Admin)], &anchor);
    assert_eq!(by_kit.map(drop), Err(Refused::NotYet));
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
fn an_owner_made_by_an_approval_makes_folders() {
    let mut team = TeamLog::new();
    team.join(CY, &pc(3));
    let ops = vec![role(CY, brain_seal::Role::Owner)];
    let asked = team.ok(&pc(1), TeamOp::Propose { ops }, 0);
    let made = |team: &TeamLog| {
        start(3, vec![member(3, Held::Admin)], &Anchor::Team(&team.team)).map(drop)
    };
    assert_eq!(made(&team), Err(Refused::NotYet));
    let proposals = vec![asked];
    team.ok(&pc(99), TeamOp::Approve { proposals }, 0);
    assert_eq!(made(&team), Ok(()));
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
    let gone = member(2, Held::Removed { until_seq: 1 });
    let removed = start(1, vec![member(1, Held::Admin), gone], &anchor);
    assert_eq!(removed.map(drop), rule("right"));

    let good = entry(LOG, 1, 1, &pc(1), create_op(members()), clear(4, None));
    let take = |e: &Entry, anchor: &Anchor| {
        Folder::create(&e.op, &e.position, &e.clear, e.hash, e.author, anchor).map(drop)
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
    let other_op = Op::Folder(FolderOp::NewEpoch { epoch: 1 });
    let other_op = entry(LOG, 1, 1, &pc(1), other_op, clear(4, None));
    assert_eq!(take(&other_op, &anchor), rule("kind"));
    let extra = entry(LOG, 1, 1, &pc(1), create_op(members()), clear(5, None));
    assert_eq!(take(&extra, &anchor), rule("wraps"));
    let linked = entry(LOG, 1, 1, &pc(1), create_op(members()), clear(4, Some(0)));
    assert_eq!(take(&linked, &anchor), rule("back link"));
    for copy in 0..4 {
        let (mut new, old) = (member(5, Held::Read), member(2, Held::Write));
        match copy {
            0 => new.device = old.device,
            1 => new.identity = old.identity,
            2 => new.wrap = old.wrap,
            _ => new.access = old.access,
        }
        let made = start(1, [members(), vec![new]].concat(), &anchor);
        assert_eq!(made.map(drop), rule("listed"), "{copy}");
    }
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
    assert!(
        Folder::create(
            &e.op,
            &e.position,
            &clear,
            e.hash,
            e.author,
            &Anchor::Team(&team)
        )
        .is_ok()
    );
    let sealed = seal_payload(&key, &[0; 256], &Sealed::Op(e.op).to_bytes());
    // With room for the rest of the entry around it.
    let bytes = Payload { clear, sealed }.to_bytes().len() + 4096;
    assert!(bytes < 524_288, "{bytes}");
}

#[test]
fn an_operation_the_folder_does_not_authorise_is_refused() {
    let mut log = FolderLog::new();
    for by in [2, 3] {
        assert_eq!(log.send(by, grant(4, Held::Read), 1), rule("not an admin"));
        assert_eq!(log.send(by, revoke(1), 0), rule("not an admin"));
        let rotate = FolderOp::NewEpoch { epoch: 2 };
        assert_eq!(log.send(by, rotate, 4), rule("not an admin"));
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
    // The batch is entry 2, so the revoke follows it.
    log.seq += 1;
    log.send(1, revoke(2), 0).unwrap();
    assert_eq!(log.write(2), rule("unlisted"));
    let listed = log.folder.access_list()[1];
    assert_eq!(listed.right, Held::Removed { until_seq: 3 });
    assert_eq!(log.send(2, grant(4, Held::Read), 1), rule("unlisted"));
    assert_eq!(log.send(1, revoke(2), 0), rule("unknown computer"));
}

#[test]
fn a_folder_operation_is_taken_only_from_the_computer_that_signed_it() {
    let team = TeamLog::new().team;
    let op = Op::Folder(FolderOp::Create {
        name: "notes".into(),
        members: members(),
    });
    let e = entry(LOG, 1, 1, &pc(1), op, clear(members().len(), None));
    let anchor = Anchor::Team(&team);
    let made = |author| Folder::create(&e.op, &e.position, &e.clear, e.hash, author, &anchor);
    assert_eq!(made(pc(2).device.access).map(drop), rule("author"));
    assert!(made(e.author).is_ok());

    let mut log = FolderLog::new();
    let mut e = log.entry(1, FolderOp::NewEpoch { epoch: 2 }, members().len());
    e.author = pc(2).device.access;
    assert_eq!(log.apply(&e), rule("author"));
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
    assert_eq!(log.write(1), Ok(()));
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
fn an_epoch_of_a_folder_that_leaves_no_room_to_rotate_is_refused() {
    let mut log = FolderLog::new();
    let most = u32::MAX / 2;
    for epoch in [u32::MAX, most + 1] {
        assert_eq!(log.send(1, FolderOp::NewEpoch { epoch }, 4), rule("epoch"));
    }
    log.send(1, FolderOp::NewEpoch { epoch: most }, 4).unwrap();
    let far = FolderOp::NewEpoch { epoch: most + 65 };
    assert_eq!(log.send(1, far, 4), rule("epoch"));
    let next = FolderOp::NewEpoch { epoch: most + 1 };
    log.send(1, next, 4).unwrap();
}

#[test]
fn a_batch_under_another_epoch_or_with_a_clear_part_is_refused() {
    let log = FolderLog::new();
    let check = |epoch, clear: Clear| {
        let mut position = log.next_position();
        position.epoch = epoch;
        let signed = SignedChanges::new(batch(2), &pc(2).key, &position, &clear);
        log.folder
            .verify_changes(&signed, &position, &clear, pc(2).device.access)
    };
    assert_eq!(check(2, Clear::default()), rule("epoch"));
    assert_eq!(check(1, clear(1, None)), rule("wraps"));
    assert_eq!(check(1, clear(0, Some(1))), rule("back link"));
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
        let made = start(1, vec![mine], &anchor);
        assert_eq!(made.map(drop), rule("creator"), "{copy}");
    }
    let good = entry(LOG, 1, 1, &pc(1), create_op(members()), clear(4, None));
    for (seq, prev, org) in [(2, [0; 32], ORG), (1, [1; 32], ORG), (1, [0; 32], [9; 16])] {
        let mut at = good.position;
        (at.seq, at.prev, at.org) = (seq, prev, org);
        let signed = SignedOp::new(good.op.op.clone(), good.op.by, &pc(1).key, &at, &good.clear);
        let made = Folder::create(&signed, &at, &good.clear, good.hash, good.author, &anchor);
        assert_eq!(made.map(drop), rule("position"));
    }
}

#[test]
fn a_batch_signed_by_another_key_or_out_of_its_place_is_refused() {
    let log = FolderLog::new();
    let at = log.next_position();
    let none = Clear::default();
    let sign = |by: u8, at: &Position| SignedChanges::new(batch(2), &pc(by).key, at, &none);
    let check = |signed: &SignedChanges, at: &Position| {
        log.folder
            .verify_changes(signed, at, &none, pc(2).device.access)
    };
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
    // Signed for one place, it is not taken at another.
    let later = Position { seq: 3, ..at };
    assert_eq!(check(&sign(2, &at), &later), rule("signature"));
    let wrong = [
        Position { seq: 1, ..at },
        Position { log: [8; 16], ..at },
        Position { org: [8; 16], ..at },
        Position {
            prev: [5; 32],
            ..at
        },
    ];
    for at in wrong {
        assert_eq!(check(&sign(2, &at), &at), rule("position"), "{at:?}");
    }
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
        let body = Op::Folder(FolderOp::NewEpoch { epoch: 2 });
        let e = entry(LOG, log.seq + 1, 2, &pc(1), body, clear(4, from));
        assert_eq!(log.apply(&e), rule("back link"));
    }
    let mut broken = log.entry(1, revoke(3), 0);
    broken.op.signature.ml_dsa[0] ^= 1;
    assert_eq!(log.apply(&broken), rule("signature"));
}

#[test]
fn a_folder_keeps_someone_who_can_write_its_members() {
    let anchor = Anchor::Pinned(hash_of(LOG, 1));
    let folder = start(1, vec![member(1, Held::Admin)], &anchor).unwrap();
    let mut log = FolderLog { folder, seq: 1 };
    assert_eq!(log.send(1, revoke(1), 0), rule("last admin"));
    assert_eq!(log.send(1, grant(1, Held::Write), 0), rule("last admin"));
}

/// What the relay asks of the list a folder leaves, so that no state has a list it refuses.
#[test]
fn a_folder_keeps_an_admin_with_no_end_date() {
    let anchor = Anchor::Pinned(hash_of(LOG, 1));
    let until = |n, end| Member {
        not_after: end,
        ..member(n, Held::Admin)
    };
    let ends = start(1, vec![until(1, Some(10))], &anchor);
    assert_eq!(ends.map(drop), rule("last admin"));
    let kit = member(99, Held::Recover);
    let folder = start(1, vec![until(1, None), until(2, Some(10)), kit], &anchor).unwrap();
    let mut log = FolderLog { folder, seq: 1 };
    let ending = FolderOp::Grant {
        member: until(1, Some(10)),
    };
    assert_eq!(log.send(2, ending, 0), rule("last admin"));
    assert_eq!(log.send(2, revoke(1), 0), rule("last admin"));
    let staying = FolderOp::Grant {
        member: until(2, None),
    };
    log.send(1, staying, 0).unwrap();
    log.send(2, revoke(1), 0).unwrap();
}

#[test]
fn a_folder_knows_that_one_it_revoked_holds_its_key_until_it_rotates() {
    let mut log = FolderLog::new();
    assert!(!log.folder.left_in_epoch());
    log.send(1, revoke(2), 0).unwrap();
    assert!(log.folder.left_in_epoch());
    log.send(1, FolderOp::NewEpoch { epoch: 2 }, 3).unwrap();
    assert!(!log.folder.left_in_epoch(), "gone before this epoch");
    log.send(1, revoke(3), 0).unwrap();
    assert!(log.folder.left_in_epoch());
}

#[test]
fn a_batch_is_taken_only_from_the_computer_that_signed_it() {
    let log = FolderLog::new();
    assert_eq!(log.write(2), Ok(()));
    for author in [1, 3, 5] {
        assert_eq!(log.write_sent_by(2, author), rule("author"));
    }
}

#[test]
fn a_pinned_create_is_taken_only_from_an_admin_it_lists() {
    let anchor = Anchor::Pinned(hash_of(LOG, 1));
    let by = |n| start(n, members(), &anchor).map(drop);
    for other in [2, 4] {
        assert_eq!(by(other), rule("creator"), "{other}");
    }
    assert_eq!(by(1), Ok(()));
}

/// Its end would leave the folder with no recovery key, and no entry would say so.
#[test]
fn a_recovery_key_with_an_end_date_is_refused() {
    let ending = Member {
        not_after: Some(0),
        ..member(99, Held::Recover)
    };
    let team = TeamLog::new().team;
    let mut listed = members();
    listed[3] = ending.clone();
    let made = start(1, listed, &Anchor::Team(&team)).map(drop);
    assert_eq!(made, rule("right"));
    let mut log = FolderLog::new();
    let grant = FolderOp::Grant { member: ending };
    assert_eq!(log.send(1, grant, 0), rule("right"));
}

/// The relay takes no list that holds a later one, so no removal could reach it either.
#[test]
fn an_end_date_the_relay_cannot_hold_is_refused() {
    let ends = |not_after| FolderOp::Grant {
        member: Member {
            not_after: Some(not_after),
            ..member(2, Held::Write)
        },
    };
    let mut log = FolderLog::new();
    assert_eq!(log.send(1, ends(1 << 53), 0), rule("right"));
    log.send(1, ends((1 << 53) - 1), 0).unwrap();

    let team = TeamLog::new().team;
    let mut listed = members();
    listed[1].not_after = Some(1 << 53);
    let made = start(1, listed, &Anchor::Team(&team)).map(drop);
    assert_eq!(made, rule("right"));
}

/// Or no `NewEpoch` could be made while it is listed.
#[test]
fn a_member_no_key_can_be_wrapped_to_is_refused() {
    let team = TeamLog::new().team;
    for wrap in no_wrap_keys() {
        let member = Member {
            wrap,
            ..member(5, Held::Read)
        };
        let listed = [members(), vec![member.clone()]].concat();
        let made = start(1, listed, &Anchor::Team(&team)).map(drop);
        assert_eq!(made, rule("wrap key"));
        let mut log = FolderLog::new();
        let grant = FolderOp::Grant { member };
        assert_eq!(log.send(1, grant, 1), rule("wrap key"));
    }
}

#[test]
fn a_folder_lists_no_more_than_it_can_rotate_for() {
    let mut log = FolderLog::new();
    let with = |n: u16, right| {
        let tag = n.to_be_bytes();
        let mut new = member(5, right);
        new.device[..2].copy_from_slice(&tag);
        new.identity.ed25519[..2].copy_from_slice(&tag);
        new.wrap.0[1152..1154].copy_from_slice(&tag);
        new.access[..2].copy_from_slice(&tag);
        FolderOp::Grant { member: new }
    };
    let many = |n| with(n, Held::Read);
    let full = (1000..2000).find_map(|n| log.send(1, many(n), 1).err());
    assert_eq!(full, Some(Refused::Rule("full")));
    let listed = log.folder.members().len();
    assert_eq!(listed, 400);
    // One it lists already takes no more room.
    log.send(1, grant(3, Held::Write), 0).unwrap();
    log.send(1, revoke(3), 0).unwrap();
    log.send(1, many(2000), 1).unwrap();
    // One it revoked takes room again.
    assert_eq!(log.send(1, grant(3, Held::Read), 1), rule("full"));
    // A recovery key takes none out, so it finds a place, and so does the one that replaces it.
    log.send(1, with(3000, Held::Recover), 1).unwrap();
    // It keeps that place only as a recovery key.
    assert_eq!(log.send(1, with(3000, Held::Write), 0), rule("full"));
    // What a recovery key grants has those places too, another recovery key made a computer as well.
    log.send(99, with(3000, Held::Write), 0).unwrap();
    log.send(1, with(3000, Held::Recover), 0).unwrap();
    let FolderOp::Grant { member: one } = many(2000) else {
        unreachable!()
    };
    let device = one.device;
    log.send(1, FolderOp::Revoke { device }, 0).unwrap();
    log.send(1, with(3000, Held::Write), 0).unwrap();
    for n in 3001..3009 {
        log.send(99, with(n, Held::Admin), 1).unwrap();
    }
    assert_eq!(log.send(99, with(3100, Held::Admin), 1), rule("full"));
    assert_eq!(log.send(1, with(3100, Held::Recover), 1), rule("full"));
    let rights = log.folder.access_list().into_iter().map(|l| l.right);
    let listed = rights
        .filter(|r| !matches!(r, Held::Removed { .. }))
        .count();
    assert_eq!(listed, 408);
    log.send(1, with(3001, Held::Write), 0).unwrap();
    assert_a_new_epoch_fits(listed);
}

/// With real keys and wraps, as for a `Create`, and room for the rest of the entry around them.
fn assert_a_new_epoch_fits(listed: usize) {
    let (key, old) = (EpochKey::random(), EpochKey::random());
    let to = vec![pc(5).device.wrap; listed];
    let clear = Clear::new(ORG, LOG, 2, &key, Some((1, &old)), &to).unwrap();
    let op = Op::Folder(FolderOp::NewEpoch { epoch: 2 });
    let e = entry(LOG, 2, 2, &pc(1), op, clear.clone());
    let sealed = seal_payload(&key, &[0; 256], &Sealed::Op(e.op).to_bytes());
    let bytes = Payload { clear, sealed }.to_bytes().len() + 4096;
    assert!(bytes < 524_288, "{bytes}");
}

#[test]
fn a_folder_entry_at_an_old_seq_off_the_chain_or_of_another_log_is_refused() {
    let mut log = FolderLog::new();
    let first = log.entry(1, grant(4, Held::Read), 1);
    log.apply(&first).unwrap();
    assert_eq!(log.apply(&first), rule("position"));
    log.seq = 2;
    for wrong in 0..3 {
        let mut e = log.entry(1, revoke(4), 0);
        match wrong {
            0 => e.position.prev = [5; 32],
            1 => e.position.org = [8; 16],
            _ => e.position.log = [8; 16],
        }
        e.op = SignedOp::new(e.op.op, e.op.by, &pc(1).key, &e.position, &e.clear);
        assert_eq!(log.apply(&e), rule("position"), "{wrong}");
        log.seq = 2;
    }
    log.send(1, revoke(4), 0).unwrap();
}

/// One added, never vouched for and removed must not stay trusted to make folders.
#[test]
fn a_computer_never_confirmed_makes_no_folder() {
    let mut team = TeamLog::new();
    team.ok(&pc(1), change(add(ADA, &pc(4))), 1);
    let made = |team: &TeamLog| {
        start(4, vec![member(4, Held::Admin)], &Anchor::Team(&team.team)).map(drop)
    };
    assert_eq!(made(&team), Err(Refused::NotYet));
    team.ok(&pc(1), change(remove(&pc(4))), 0);
    assert_eq!(made(&team), Err(Refused::NotYet));
}
