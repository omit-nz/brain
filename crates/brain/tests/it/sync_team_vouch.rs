//! Whose word lets a folder in: folders made by an owner's computer the team later lets go, which
//! was an admin of them and could list any keys under any id.

use brain_seal::{Anchor, Clear, EpochKey, Folder, FolderOp, Held, Member, Op, Proposable, TeamOp};
use brain_sync::SyncError;
use brain_sync::team;
use brain_wire::{Entry, Id, Right};

use crate::sync_log::{Computer, World, commit, listed, opened, signed_entry};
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
    let taken = team::accept(&bea.state, &bea.keys, LOG, here.path());
    assert_eq!(taken, Err(SyncError::Refused(404)));
    assert_eq!(bea.state.folder(LOG).unwrap(), None);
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
