//! Whose word lets a folder in: folders made by an owner's computer the team later lets go, which
//! was an admin of them and could list any keys under any id.

use brain_seal::{Anchor, Clear, EpochKey, Folder, FolderOp, Held, Member, Op, Proposable, TeamOp};
use brain_sync::SyncError;
use brain_sync::team;
use brain_wire::{Entry, Id, Listed, Right};

use crate::sync_log::{Computer, World, commit, listed, now_ms, opened, signed_entry};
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
        let op = Op::Folder(FolderOp::Revoke { device });
        let before = self.entries.last().unwrap();
        let entry = signed_entry(by, LOG, Some(before), &self.key, op, Clear::default());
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
    let taken = team::accept(&bea.state, &bea.keys, LOG, here.path());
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
        team::accept(&w.first.state, &w.first.keys, LOG, here.path()).unwrap();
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

/// Taking the folder is cut short by a path `sync.db` cannot hold.
#[cfg(unix)]
#[test]
fn a_folder_is_never_taken_with_no_yes_kept() {
    use std::os::unix::ffi::OsStrExt;
    let t = team3();
    let w = &t.world;
    let (log, _dir) = share(&t, &["Bea"]);
    reads(w, &t.bea, log).unwrap();
    let (state, keys) = (&t.bea.state, &t.bea.keys);
    let bad = std::path::Path::new(std::ffi::OsStr::from_bytes(b"/tmp/\xff"));
    assert!(team::accept(state, keys, log, bad).is_err());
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
    let taken = team::accept(state, keys, log, here.path());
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
    let shared = team::share(&party(w, &new), dir.path(), "plans", &["Bea".into()]);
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
    let shared = team::share(&party(w, &w.first), dir.path(), "plans", &names);
    assert_eq!(shared, Err(SyncError::Refused(400)));
    assert_eq!(posts(&w.relay), before);
    team::share(&party(w, &w.first), dir.path(), "plans", &names[1..]).unwrap();
}
