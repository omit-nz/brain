//! Whose word lets a folder in: folders made by an owner's computer the team later lets go, which
//! was an admin of them and could list any keys under any id.

use brain_seal::{
    Anchor, Clear, EpochKey, Folder, FolderOp, Held, Member, Op, Proposable, Role, TeamOp,
};
use brain_sync::SyncError;
use brain_sync::team;
use brain_wire::{Entry, Id, Listed, Page, Right};

use crate::sync_log::{
    Computer, World, commit, folder_at, get, listed, now_ms, opened, signed_entry,
};
use crate::sync_team::*;

const LOG: Id = Id([0x77; 16]);

/// A folder log written entry by entry, as one who can sign with any key they hold would.
struct ByHand {
    key: EpochKey,
    entries: Vec<Entry>,
    folder: Folder,
}

impl ByHand {
    fn new(world: &World, by: &Computer, members: Vec<Member>) -> ByHand {
        let key = EpochKey::random();
        let wraps: Vec<_> = members.iter().map(|m| m.wrap.clone()).collect();
        let clear = Clear::new(crate::sync_log::ORG.0, LOG.0, 1, &key, None, &wraps).unwrap();
        let op = Op::Folder(FolderOp::Create {
            name: "plans".into(),
            members,
        });
        let entry = signed_entry(by, LOG, None, &key, op, clear);
        let (op, clear) = opened(&key, &entry);
        let team = team(world);
        let folder = Folder::create(
            &op,
            &position(&entry),
            &clear,
            entry.hash(),
            entry.author,
            &Anchor::Team(&team),
        )
        .unwrap();
        let access = Some((0, 1, listed(folder.access_list())));
        commit(&world.relay, by, vec![entry.clone()], access);
        ByHand {
            key,
            entries: vec![entry],
            folder,
        }
    }

    fn revoke(&mut self, world: &World, by: &Computer, device: [u8; 16]) {
        self.add(world, by, FolderOp::Revoke { device }, Clear::default());
    }

    fn grant(&mut self, world: &World, by: &Computer, member: Member) {
        let wraps = [member.wrap.clone()];
        let org = crate::sync_log::ORG.0;
        let clear = Clear::new(org, LOG.0, 1, &self.key, None, &wraps).unwrap();
        self.add(world, by, FolderOp::Grant { member }, clear);
    }

    fn add(&mut self, world: &World, by: &Computer, op: FolderOp, clear: Clear) {
        let before = self.entries.last().unwrap();
        let entry = signed_entry(by, LOG, Some(before), &self.key, Op::Folder(op), clear);
        let (op, clear) = opened(&self.key, &entry);
        self.folder
            .apply(&op, &position(&entry), &clear, entry.hash(), entry.author)
            .unwrap();
        self.entries.push(entry.clone());
        let mut keys = listed(self.folder.access_list());
        for l in &mut keys {
            if let Right::Removed { until_seq, hash } = &mut l.right {
                *hash = self.entries[*until_seq as usize - 1].hash();
            }
        }
        let version = self.entries.len() as u64 - 1;
        commit(&world.relay, by, vec![entry], Some((version, 1, keys)));
    }
}

/// Keys of its own under the id of `of`.
fn posing(world: &World, n: u8, of: &Computer) -> Computer {
    let mut computer = teammate(world, n);
    computer.id = of.id;
    computer
}

fn let_go(world: &World, computer: &Computer) {
    let device = computer.id;
    by_hand(
        world,
        TeamOp::Change(Proposable::RemoveDevice { device }),
        &[],
    );
}

fn assert_not_offered(t: &Team3) {
    let bea = &t.bea;
    reads(&t.world, bea, LOG).unwrap();
    assert_eq!(team::offered(&party(&t.world, bea)).unwrap(), []);
    let here = tempfile::tempdir().unwrap();
    let taken = team::accept(&bea.state, &bea.keys, LOG, folder_at(here.path()));
    assert_eq!(taken, Err(SyncError::Refused(404)));
    assert_eq!(bea.state.folder(LOG).unwrap(), None);
}

/// The owner is offered the world's own folder besides.
fn is_offered(world: &World, computer: &Computer) -> bool {
    let offered = team::offered(&party(world, computer)).unwrap();
    offered.iter().any(|(log, _)| *log == LOG)
}

fn is_removed(world: &World, computer: &Computer) -> bool {
    let right = right_of(world, LOG, computer);
    matches!(right, Some(Right::Removed { .. }))
}

#[test]
fn a_folder_vouched_for_by_other_keys_under_an_owners_id_is_not_offered() {
    let t = team3();
    let w = &t.world;
    let false_owner = posing(w, 40, &w.first);
    let members = vec![
        w.second.member(Held::Admin),
        false_owner.member(Held::Admin),
        w.kit.member(Held::Recover),
        t.bea.member(Held::Write),
    ];
    let mut made = ByHand::new(w, &w.second, members);
    made.revoke(w, &false_owner, w.second.id);
    let_go(w, &w.second);
    assert_not_offered(&t);
}

#[test]
fn a_kit_with_other_keys_under_the_teams_kits_id_is_given_no_new_key() {
    let t = team3();
    let w = &t.world;
    let false_kit = posing(w, 41, &w.kit);
    let members = vec![
        w.second.member(Held::Admin),
        w.first.member(Held::Admin),
        false_kit.member(Held::Recover),
        t.bea.member(Held::Write),
    ];
    ByHand::new(w, &w.second, members);
    let_go(w, &w.second);
    reads(w, &w.first, LOG).unwrap();
    // It cannot be taken out, which the pass says, and nothing else waits for that.
    let passed = team::owner_pass(&party(w, &w.first));
    assert_eq!(passed, Err(SyncError::Refused(403)));
    assert!(is_removed(w, &w.second));
    assert_eq!(epochs_opened_by(w, LOG, &w.first), [1, 2]);
    assert_eq!(epochs_opened_by(w, LOG, &false_kit), [1]);
    assert_not_offered(&t);
    assert!(!is_offered(w, &w.first));
}

/// The pass is made unasked, so it is nobody's yes: an owner's is.
#[test]
fn a_former_owners_folder_is_offered_once_an_owner_of_now_has_taken_it() {
    for right in [Held::Write, Held::Admin] {
        let t = team3();
        let w = &t.world;
        let members = vec![
            w.second.member(Held::Admin),
            w.first.member(Held::Admin),
            w.kit.member(Held::Recover),
            t.bea.member(right),
        ];
        ByHand::new(w, &w.second, members);
        let_go(w, &w.second);
        reads(w, &w.first, LOG).unwrap();
        // A computer the team adds is let in by nobody's word either.
        let bea3 = teammate(w, 10);
        add(w, BEA, "Bea", &bea3);
        team::owner_pass(&party(w, &w.first)).unwrap();
        assert!(is_removed(w, &w.second));
        assert_eq!(right_of(w, LOG, &t.bea), Some(Right::Write));
        assert_eq!(right_of(w, LOG, &bea3), None);
        assert_not_offered(&t);

        let owner = party(w, &w.first);
        assert!(is_offered(w, &w.first));
        let here = tempfile::tempdir().unwrap();
        team::accept(&w.first.state, &w.first.keys, LOG, folder_at(here.path())).unwrap();
        team::owner_pass(&owner).unwrap();
        for bea in [&t.bea, &bea3] {
            reads(w, bea, LOG).unwrap();
            let offered = team::offered(&party(w, bea)).unwrap();
            assert_eq!(offered, [(LOG, "plans".to_string())]);
        }
        let before = posts(&w.relay);
        team::owner_pass(&owner).unwrap();
        assert_eq!(posts(&w.relay), before, "each is listed again once");
    }
}

#[test]
fn an_owner_whose_right_ends_makes_it_last_before_the_other_admin_goes() {
    let t = team3();
    let w = &t.world;
    let ends = Member {
        not_after: Some(now_ms() + 86_400_000),
        ..w.first.member(Held::Admin)
    };
    let members = vec![
        w.second.member(Held::Admin),
        ends,
        w.kit.member(Held::Recover),
        t.bea.member(Held::Write),
    ];
    ByHand::new(w, &w.second, members);
    let_go(w, &w.second);
    reads(w, &w.first, LOG).unwrap();
    team::owner_pass(&party(w, &w.first)).unwrap();
    assert!(is_removed(w, &w.second));
    assert_eq!(epochs_opened_by(w, LOG, &w.second), [1]);
    let key = w.first.access.key.verifying_key().to_bytes();
    let keys = access(w, LOG).keys;
    let mine: &Listed = keys.iter().find(|l| l.key == key).unwrap();
    assert_eq!((mine.right, mine.not_after), (Right::Admin, None));
}

#[test]
fn a_recovery_key_that_cannot_be_revoked_does_not_keep_a_computer_in() {
    let t = team3();
    let w = &t.world;
    let stray = teammate(w, 42);
    let members = vec![
        w.second.member(Held::Admin),
        w.first.member(Held::Admin),
        w.kit.member(Held::Recover),
        stray.member(Held::Recover),
        t.bea.member(Held::Write),
    ];
    let mut made = ByHand::new(w, &w.second, members);
    made.revoke(w, &w.second, w.kit.id);
    let_go(w, &w.second);
    reads(w, &w.first, LOG).unwrap();
    let passed = team::owner_pass(&party(w, &w.first));
    assert_eq!(passed, Err(SyncError::Refused(403)));
    assert!(is_removed(w, &w.second));
    assert_eq!(epochs_opened_by(w, LOG, &w.second), [1]);
    assert_eq!(epochs_opened_by(w, LOG, &stray), [1]);
    assert_eq!(epochs_opened_by(w, LOG, &t.bea), [1, 2]);
}

/// Taking the folder is cut short just where it is mapped.
#[test]
fn a_folder_is_never_taken_with_no_yes_kept() {
    let t = team3();
    let w = &t.world;
    let (log, dir) = share(&t, &["Bea"]);
    reads(w, &t.bea, log).unwrap();
    let (state, keys) = (&t.bea.state, &t.bea.keys);
    let db = rusqlite::Connection::open(t.bea.dir().join("sync.db")).unwrap();
    db.execute_batch(
        "CREATE TRIGGER cut BEFORE INSERT ON folders BEGIN SELECT RAISE(ABORT, 'cut'); END",
    )
    .unwrap();
    assert!(team::accept(state, keys, log, folder_at(dir.path())).is_err());
    assert!(state.consent(log).unwrap().is_some());
    assert_eq!(team::offered(&party(w, &t.bea)).unwrap().len(), 1);
}

#[test]
fn a_lowered_right_keeps_its_end_date() {
    let t = team3();
    let w = &t.world;
    let (log, _dir) = share(&t, &["Bea"]);
    let end = Some(now_ms() + 86_400_000);
    let member = Member {
        not_after: end,
        ..t.bea.member(Held::Admin)
    };
    let key = member.access;
    folder_by_hand(w, log, FolderOp::Grant { member }, &[], |keys, _| {
        for listed in keys.iter_mut().filter(|l| l.key == key) {
            (listed.right, listed.not_after) = (Right::Admin, end);
        }
    });
    team::owner_pass(&party(w, &w.first)).unwrap();
    let listed = access(w, log).keys.into_iter().find(|l| l.key == key);
    let listed = listed.unwrap();
    assert_eq!((listed.right, listed.not_after), (Right::Write, end));
}

#[test]
fn a_folder_that_fails_or_is_stopped_holds_up_no_other() {
    let t = team3();
    let w = &t.world;
    let logs = [share(&t, &["Bea"]).0, share(&t, &["Bea"]).0];
    let_go(w, &t.bea2);
    // The first of the two in the order the pass takes them.
    let held = w.first.state.logs().unwrap();
    let failing = held.into_iter().find(|log| logs.contains(log)).unwrap();
    {
        let cut = CutAfter::new(&w.relay, failing, 0);
        let mut p = party(w, &w.first);
        p.transport = &cut;
        assert_eq!(team::owner_pass(&p), Err(SyncError::Offline));
        let other = logs.into_iter().find(|log| *log != failing).unwrap();
        let right = right_of(w, other, &t.bea2);
        assert!(matches!(right, Some(Right::Removed { .. })), "{right:?}");
    }
    // A log that has stopped is not asked for, and holds up no pass.
    while w.first.state.stopped(failing).unwrap().is_none() {
        w.first.state.record_refusal(failing, 403).unwrap();
    }
    w.relay.sent.lock().unwrap().clear();
    team::owner_pass(&party(w, &w.first)).unwrap();
    let sent = w.relay.sent.lock().unwrap();
    assert!(sent.iter().all(|(_, path)| !path.contains(&failing.hex())));
}

#[test]
fn a_computer_revoked_from_a_folder_is_not_offered_it() {
    let t = team3();
    let w = &t.world;
    let (log, _dir) = share(&t, &["Bea"]);
    reads(w, &t.bea2, log).unwrap();
    assert_eq!(team::offered(&party(w, &t.bea2)).unwrap().len(), 1);
    revoke_from_folder(w, log, &t.bea2);
    assert_eq!(reads(w, &t.bea2, log), Err(SyncError::Removed));
    assert_eq!(team::offered(&party(w, &t.bea2)).unwrap(), []);
}

#[test]
fn a_folder_whose_wipe_runs_is_neither_offered_nor_taken() {
    let t = team3();
    let w = &t.world;
    let (log, _dir) = share(&t, &["Bea"]);
    reads(w, &t.bea, log).unwrap();
    let (state, keys) = (&t.bea.state, &t.bea.keys);
    state.start_wipe(log, 1).unwrap();
    assert_eq!(team::offered(&party(w, &t.bea)).unwrap(), []);
    let here = tempfile::tempdir().unwrap();
    let taken = team::accept(state, keys, log, folder_at(here.path()));
    assert_eq!(taken, Err(SyncError::Refused(409)));
}

#[test]
fn an_owners_computer_nobody_has_confirmed_shares_nothing() {
    let t = team3();
    let w = &t.world;
    let new = teammate(w, 25);
    let added = Proposable::AddDevice {
        person: crate::sync_log::PERSON,
        name: "owner".into(),
        device: new.device(),
    };
    by_hand(w, TeamOp::Change(added), &[new.device()]);
    let dir = tempfile::tempdir().unwrap();
    let shared = team::share(
        &party(w, &new),
        folder_at(dir.path()),
        "plans",
        &["Bea".into()],
    );
    assert_eq!(shared, Err(SyncError::Refused(403)));
}

#[test]
fn a_share_with_more_people_than_one_entry_lists_is_refused() {
    let t = team3();
    let w = &t.world;
    let many: Vec<Computer> = (100..199).map(|n| teammate(w, n)).collect();
    let names: Vec<String> = many.iter().map(|c| format!("n{}", c.id[0])).collect();
    add_many(w, &many, |c| (c.id, format!("n{}", c.id[0])));
    let dir = tempfile::tempdir().unwrap();
    let before = posts(&w.relay);
    // This computer and the kit take two of the hundred places.
    let shared = team::share(&party(w, &w.first), folder_at(dir.path()), "plans", &names);
    assert_eq!(shared, Err(SyncError::Refused(400)));
    assert_eq!(posts(&w.relay), before);
    team::share(
        &party(w, &w.first),
        folder_at(dir.path()),
        "plans",
        &names[1..],
    )
    .unwrap();
}

/// What a former owner's computer writes before a pass takes it out is no owner's word, and what
/// it wrote while it was one still is.
#[test]
fn a_grant_made_by_a_computer_already_let_go_is_never_stood_for() {
    let t = team3();
    let w = &t.world;
    let members = vec![
        w.second.member(Held::Admin),
        w.first.member(Held::Admin),
        w.kit.member(Held::Recover),
        t.bea.member(Held::Write),
        t.bea2.member(Held::Write),
    ];
    let mut made = ByHand::new(w, &w.second, members);
    reads(w, &w.first, LOG).unwrap();
    let here = tempfile::tempdir().unwrap();
    team::accept(&w.first.state, &w.first.keys, LOG, folder_at(here.path())).unwrap();
    let [late, again] = [30, 31].map(|n| teammate(w, n));
    add(w, [30; 16], "Late", &late);
    add(w, [31; 16], "Again", &again);
    made.grant(w, &w.second, late.member(Held::Write));
    made.grant(w, &w.second, again.member(Held::Write));
    team::owner_pass(&party(w, &w.first)).unwrap();
    let page: Page = get(&w.relay, &w.first, LOG, "entries?after=0");
    assert_eq!(page.entries.len(), made.entries.len(), "all is in step");

    let_go(w, &w.second);
    made.grant(w, &w.second, t.cy.member(Held::Write));
    made.revoke(w, &w.second, again.id);
    made.grant(w, &w.second, again.member(Held::Write));
    made.add(
        w,
        &w.second,
        FolderOp::Grant {
            member: late.member(Held::Write),
        },
        Clear::default(),
    );
    let cy2 = teammate(w, 32);
    add(w, CY, "Cy", &cy2);
    team::owner_pass(&party(w, &w.first)).unwrap();
    assert!(is_removed(w, &w.second));
    assert_eq!(right_of(w, LOG, &cy2), None);
    for (who, computer, offered) in [
        ("listed when the owner took the folder", &t.bea, true),
        ("listed by an owner, and after that as it was", &late, true),
        ("listed by a computer let go", &t.cy, false),
        ("listed again by a computer let go", &again, false),
    ] {
        reads(w, computer, LOG).unwrap();
        assert_eq!(is_offered(w, computer), offered, "{who}");
    }
}

/// The pass lists each owner's computer unasked, in a folder nobody took too, so that is no word
/// for one who is an owner no more.
#[test]
fn an_owner_the_pass_listed_is_not_offered_the_folder_once_a_member() {
    let t = team3();
    let w = &t.world;
    let members = vec![
        w.second.member(Held::Admin),
        w.first.member(Held::Admin),
        w.kit.member(Held::Recover),
    ];
    ByHand::new(w, &w.second, members);
    let set_role = |role| Proposable::SetRole { person: CY, role };
    by_hand(w, TeamOp::Change(set_role(Role::Owner)), &[]);
    reads(w, &w.first, LOG).unwrap();
    team::owner_pass(&party(w, &w.first)).unwrap();
    assert_eq!(right_of(w, LOG, &t.cy), Some(Right::Admin));
    reads(w, &t.cy, LOG).unwrap();
    assert!(is_offered(w, &t.cy));
    // And one they shared while an owner, which no other owner has taken.
    let dir = tempfile::tempdir().unwrap();
    let theirs = team::share(
        &party(w, &t.cy),
        folder_at(dir.path()),
        "theirs",
        &["Bea".into()],
    )
    .unwrap();
    reads(w, &t.bea, theirs).unwrap();
    assert_eq!(team::offered(&party(w, &t.bea)).unwrap().len(), 1);

    let ops = vec![set_role(Role::Member)];
    by_hand(w, TeamOp::Propose { ops }, &[]);
    let proposals = vec![team(w).pending()[0].hash];
    by_hand_of(w, TeamOp::Approve { proposals }, &w.kit, &[]);
    team::owner_pass(&party(w, &w.first)).unwrap();
    assert_eq!(right_of(w, LOG, &t.cy), Some(Right::Write));
    reads(w, &t.cy, LOG).unwrap();
    assert!(!is_offered(w, &t.cy));
    reads(w, &t.bea, theirs).unwrap();
    assert_eq!(team::offered(&party(w, &t.bea)).unwrap(), []);
}

#[test]
fn a_key_listed_under_another_id_keeps_no_removed_computer_in() {
    let t = team3();
    let w = &t.world;
    let [taken, last] = [30, 31].map(|n| teammate(w, n));
    add(w, crate::sync_log::PERSON, "owner", &taken);
    add(w, [31; 16], "Last", &last);
    let under = |device, of: &Computer| Member {
        device,
        ..of.member(Held::Write)
    };
    let members = vec![
        w.second.member(Held::Admin),
        w.first.member(Held::Admin),
        under([60; 16], &w.kit),
        under([61; 16], &taken),
        t.bea.member(Held::Write),
        last.member(Held::Admin),
    ];
    ByHand::new(w, &w.second, members);
    let_go(w, &w.second);
    reads(w, &w.first, LOG).unwrap();
    // The kit and that owner's computer can never be listed here, which the pass says.
    let passed = team::owner_pass(&party(w, &w.first));
    assert_eq!(passed, Err(SyncError::Refused(403)));
    assert!(is_removed(w, &w.second));
    assert_eq!(epochs_opened_by(w, LOG, &w.second), [1]);
    assert_eq!(epochs_opened_by(w, LOG, &t.bea), [1, 2]);
    assert_eq!(right_of(w, LOG, &last), Some(Right::Write));
}

#[test]
fn a_computer_whose_key_stands_under_another_id_keeps_no_other_out() {
    let t = team3();
    let w = &t.world;
    let (log, _dir) = share(&t, &["Bea", "Cy"]);
    let [bea3, cy2] = [30, 31].map(|n| teammate(w, n));
    let device = brain_seal::Device {
        id: [60; 16],
        ..bea3.device()
    };
    slip_in(w, log, device, Held::Write);
    add(w, BEA, "Bea", &bea3);
    add(w, CY, "Cy", &cy2);
    let passed = team::owner_pass(&party(w, &w.first));
    assert_eq!(passed, Err(SyncError::Refused(403)));
    assert_eq!(right_of(w, log, &cy2), Some(Right::Write));
}

/// Listed again as they were by a computer let go, before any pass has run since the share.
#[test]
fn a_share_is_the_owners_word_for_everyone_it_lists() {
    let t = team3();
    let w = &t.world;
    let (log, _dir) = share(&t, &["Bea"]);
    let_go(w, &w.second);
    let member = t.bea.member(Held::Write);
    folder_by_hand_of(
        w,
        log,
        &w.second,
        FolderOp::Grant { member },
        &[],
        |_, _| {},
    );
    team::owner_pass(&party(w, &w.first)).unwrap();
    reads(w, &t.bea, log).unwrap();
    assert_eq!(team::offered(&party(w, &t.bea)).unwrap().len(), 1);
}

#[test]
fn a_folder_taken_as_a_member_is_no_owners_word_later() {
    let t = team3();
    let w = &t.world;
    let members = vec![
        w.second.member(Held::Admin),
        w.first.member(Held::Admin),
        w.kit.member(Held::Recover),
        t.bea.member(Held::Write),
        t.cy.member(Held::Write),
    ];
    ByHand::new(w, &w.second, members);
    reads(w, &t.bea, LOG).unwrap();
    let here = tempfile::tempdir().unwrap();
    team::accept(&t.bea.state, &t.bea.keys, LOG, folder_at(here.path())).unwrap();
    let_go(w, &w.second);
    let role = Role::Owner;
    by_hand(
        w,
        TeamOp::Change(Proposable::SetRole { person: BEA, role }),
        &[],
    );
    reads(w, &w.first, LOG).unwrap();
    team::owner_pass(&party(w, &w.first)).unwrap();
    assert_eq!(right_of(w, LOG, &t.bea), Some(Right::Admin));
    team::owner_pass(&party(w, &t.bea)).unwrap();
    reads(w, &t.cy, LOG).unwrap();
    assert!(!is_offered(w, &t.cy));
}
