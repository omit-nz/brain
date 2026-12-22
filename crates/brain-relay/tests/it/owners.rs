//! `POST /owners`, the `Admin` and `Recover` rows it alone changes, and how much a log takes.

use brain_relay::{What, new_folder, take_keys, take_report};
use brain_wire::{AccessState, Head, Id, Listed, Method, Owners, Report, Right, TeamKeys, Wire};

use crate::cuts::{Team, owed, writes};
use crate::support::{FOLDER, Log, NOW, ORG, body, key, listed, public, status, write};

const OWNER: u8 = 1;
const THIEF: u8 = 5;

pub(crate) fn owners(number: u64, admins: &[u8], recovery: u8) -> Owners {
    Owners {
        number,
        admins: admins.iter().map(|n| public(*n)).collect(),
        recovery: public(recovery),
        at_ms: NOW,
        kit_signature: [0; 64],
    }
}

/// `body` sent by key `n` with the signature of `kit`.
pub(crate) fn posts(team: &Log, n: u8, kit: u8, body: Owners) -> u16 {
    let signed = body.sign(&key(kit), ORG).to_bytes();
    status(&team.call(n, What::PostOwners, Method::Post, "/owners", signed))
}

fn state(log: &Log, n: u8) -> AccessState {
    let then = log.call(n, What::GetAccess, Method::Get, "/access", Vec::new());
    AccessState::from_bytes(&body(then)).unwrap()
}

fn right(log: &Log, n: u8) -> Option<Right> {
    let keys = state(log, OWNER).keys;
    keys.iter().find(|l| l.key == public(n)).map(|l| l.right)
}

/// A list alone, by key `n`, over the version there is now.
fn lists(log: &Log, n: u8, keys: &[Listed]) -> u16 {
    let version = state(log, OWNER).version;
    log.commit(n, Vec::new(), Some(write(version, 1, keys)))
}

/// A team whose thief is an owner too, with the kit of key 3.
fn robbed() -> Team {
    let all = Team::new();
    let keys = [
        listed(OWNER, Right::Admin),
        listed(THIEF, Right::Admin),
        listed(2, Right::Read),
        listed(3, Right::Recover),
    ];
    assert_eq!(lists(&all.team, OWNER, &keys), 200);
    all.deliver();
    all
}

#[test]
fn a_commit_takes_no_admin_row() {
    let all = robbed();
    let ending = Listed {
        not_after: Some(NOW + 1),
        ..listed(OWNER, Right::Admin)
    };
    let mine = || listed(THIEF, Right::Admin);
    for keys in [
        vec![mine()],
        vec![mine(), listed(OWNER, Right::Read)],
        vec![mine(), ending],
        vec![mine(), listed(OWNER, all.team.removed(1))],
    ] {
        assert_eq!(lists(&all.team, THIEF, &keys), 200);
        assert_eq!(right(&all.team, OWNER), Some(Right::Admin));
    }
    let kept = state(&all.team, OWNER).keys;
    assert!(kept.iter().all(|l| l.not_after.is_none()));
    // The rest of the list is taken.
    assert_eq!(right(&all.team, 2), None);
    // The same commit again is the resend it is, and not another write.
    let version = state(&all.team, OWNER).version;
    let again = Some(write(
        version - 1,
        1,
        &[mine(), listed(OWNER, all.team.removed(1))],
    ));
    assert_eq!(all.team.commit(THIEF, Vec::new(), again), 200);
    assert_eq!(state(&all.team, OWNER).version, version);
    // An ordinary commit adds one, without an end.
    let ending = Listed {
        not_after: Some(NOW + 1),
        ..listed(8, Right::Admin)
    };
    assert_eq!(
        lists(&all.team, OWNER, &[listed(6, Right::Admin), ending]),
        200
    );
    assert_eq!(right(&all.team, 6), Some(Right::Admin));
    assert_eq!(right(&all.team, 8), Some(Right::Read));
}

#[test]
fn a_lowered_key_is_never_admin_again_without_owners() {
    let all = robbed();
    // Added a moment before, and falls with the thief.
    let more = [listed(6, Right::Admin), listed(2, Right::Read)];
    assert_eq!(lists(&all.team, THIEF, &more), 200);
    assert_eq!(posts(&all.team, OWNER, 3, owners(1, &[OWNER], 3)), 200);
    for n in [THIEF, 6] {
        assert_eq!(right(&all.team, n), Some(Right::Read));
        assert_eq!(writes(&all.team, n), 403);
    }
    let again = [listed(THIEF, Right::Admin), listed(6, Right::Read)];
    assert_eq!(lists(&all.team, OWNER, &again), 200);
    assert_eq!(right(&all.team, THIEF), Some(Right::Read));
    // Nor once it was dropped or removed in between.
    let gone = [listed(6, all.team.removed(1))];
    assert_eq!(lists(&all.team, OWNER, &gone), 200);
    let back = [listed(THIEF, Right::Admin), listed(6, Right::Admin)];
    assert_eq!(lists(&all.team, OWNER, &back), 200);
    assert_eq!(right(&all.team, THIEF), Some(Right::Read));
    assert_ne!(right(&all.team, 6), Some(Right::Admin));
    assert_eq!(posts(&all.team, OWNER, 3, owners(2, &[OWNER, 6], 3)), 200);
    assert_eq!(right(&all.team, 6), Some(Right::Admin));
    assert_eq!(writes(&all.team, 6), 200);
}

#[test]
fn a_second_recover_row_is_never_taken() {
    let recovers = |log: &Log| -> Vec<_> {
        let keys = state(log, OWNER).keys.into_iter();
        keys.filter(|l| l.right == Right::Recover)
            .map(|l| l.key)
            .collect()
    };
    let all = robbed();
    for log in [&all.team, &all.folder] {
        for keys in [
            [listed(OWNER, Right::Admin), listed(9, Right::Recover)],
            [listed(OWNER, Right::Admin), listed(3, Right::Read)],
        ] {
            assert_eq!(lists(log, OWNER, &keys), 200);
            assert_eq!(recovers(log), [public(3)]);
            assert_eq!(right(log, 9), None);
        }
    }
    // A team starts with one, that does not end.
    let ending = Listed {
        not_after: Some(NOW + 1),
        ..listed(3, Right::Recover)
    };
    for kits in [
        vec![],
        vec![listed(3, Right::Recover), listed(9, Right::Recover)],
        vec![ending],
    ] {
        let team = Log::new(ORG);
        let keys = [vec![listed(OWNER, Right::Admin)], kits].concat();
        let made = team.commit(OWNER, team.entries(OWNER, 1, 1), Some(write(0, 1, &keys)));
        assert_eq!(made, 400);
    }
}

#[test]
fn a_writer_cannot_hold_off_its_own_removal() {
    let all = Team::new();
    let version = state(&all.folder, OWNER).version;
    let without = write(version, 1, &[listed(OWNER, Right::Admin)]);
    for _ in 0..3 {
        assert_eq!(writes(&all.folder, 2), 200);
    }
    assert_eq!(all.folder.commit(OWNER, Vec::new(), Some(without)), 200);
    assert_eq!(writes(&all.folder, 2), 403);
}

/// Fills the log to the last byte an ordinary write may take.
fn fill(log: &Log) {
    let full = "UPDATE size SET bytes = 4294967296";
    assert_eq!(log.conn.execute(full, []).unwrap(), 1);
}

#[test]
fn a_full_log_still_takes_a_removal() {
    let all = robbed();
    let keys = [listed(OWNER, Right::Admin), listed(2, Right::Write)];
    fill(&all.folder);
    fill(&all.team);
    for n in [OWNER, 2] {
        assert_eq!(writes(&all.folder, n), 429);
    }
    let blob = brain_wire::Blobs {
        blobs: vec![b"more".to_vec()],
    };
    let sent = all
        .folder
        .call(2, What::PostBlobs, Method::Post, "/b", blob.to_bytes());
    assert_eq!(status(&sent), 429);
    // A list alone that adds nothing to what is kept needs no room.
    assert_eq!(lists(&all.folder, OWNER, &keys), 200);
    assert_eq!(writes(&all.team, THIEF), 429);

    assert_eq!(posts(&all.team, OWNER, 3, owners(1, &[OWNER], 3)), 200);
    all.deliver();
    for log in [&all.team, &all.folder] {
        let gone = [listed(OWNER, Right::Admin), listed(2, log.removed(1))];
        let access = write(state(log, OWNER).version, 2, &gone);
        let entries = log.entries(OWNER, 2, 1);
        assert_eq!(log.commit(OWNER, entries, Some(access)), 200);
    }
    // The room is for the keys it named.
    let members = [listed(4, Right::Write)];
    let access = write(state(&all.folder, OWNER).version, 2, &members);
    assert_eq!(all.folder.commit(OWNER, Vec::new(), Some(access)), 200);
    let entries = all.folder.entries(4, 2, 1);
    assert_eq!(all.folder.commit(4, entries, None), 429);
    // And it is an end too.
    let far = "UPDATE size SET bytes = bytes + 67108864";
    all.folder.conn.execute(far, []).unwrap();
    let entries = all.folder.entries(OWNER, 2, 1);
    assert_eq!(all.folder.commit(OWNER, entries, None), 429);
}

#[test]
fn a_key_writes_so_much_in_a_day_and_owners_gives_new_room() {
    let mut all = Team::new();
    let spend = |log: &Log| {
        let all_of_it = "UPDATE spent SET bytes = 1073741824";
        assert!(log.conn.execute(all_of_it, []).unwrap() > 0);
    };
    assert_eq!(writes(&all.folder, 2), 200);
    spend(&all.folder);
    assert_eq!(writes(&all.folder, 2), 429);
    let blobs = brain_wire::Blobs {
        blobs: vec![b"more".to_vec()],
    };
    let blobs = blobs.to_bytes();
    let sent = all
        .folder
        .call(2, What::PostBlobs, Method::Post, "/b", blobs);
    assert_eq!(status(&sent), 429);
    assert_eq!(writes(&all.folder, OWNER), 429);
    assert_eq!(posts(&all.team, OWNER, 3, owners(1, &[OWNER], 3)), 200);
    all.deliver();
    assert_eq!(writes(&all.folder, OWNER), 200);
    assert_eq!(writes(&all.folder, 2), 429);
    all.folder.now += 24 * 60 * 60 * 1000;
    assert_eq!(writes(&all.folder, 2), 200);
}

#[test]
fn what_a_log_holds_is_counted_as_it_grows() {
    let log = Log::new(FOLDER);
    log.make(OWNER, &[]);
    let size = || -> i64 {
        let sql = "SELECT bytes FROM size";
        log.conn.query_row(sql, [], |r| r.get(0)).unwrap()
    };
    let before = size();
    let entries = log.entries(OWNER, 1, 1);
    let bytes = entries[0].to_bytes().len() as i64;
    assert_eq!(log.commit(OWNER, entries, None), 200);
    assert_eq!(size(), before + bytes);
    log.atomically(|db| brain_relay::record_blobs(db, &[[7; 32]]))
        .unwrap();
    assert_eq!(size(), before + bytes + 100);
    // Held already.
    log.atomically(|db| brain_relay::record_blobs(db, &[[7; 32]]))
        .unwrap();
    assert_eq!(size(), before + bytes + 100);
}

fn folder(n: u32) -> Id {
    let mut id = [9; 16];
    id[..4].copy_from_slice(&n.to_be_bytes());
    Id(id)
}

#[test]
fn many_full_logs_leave_room_for_a_removal() {
    let all = robbed();
    let asks = |log| {
        all.team
            .atomically(|db| new_folder(db, NOW, &public(THIEF), log))
            .unwrap()
    };
    // One folder is there already.
    for n in 1..1000 {
        asks(folder(n)).unwrap();
        let report = Report {
            log: folder(n),
            head: Head {
                seq: 1,
                hash: [1; 32],
            },
            access_version: 1,
            readers: vec![listed(2, Right::Write), listed(THIEF, Right::Admin)],
        };
        all.team.atomically(|db| take_report(db, &report)).unwrap();
    }
    assert_eq!(asks(folder(1000)).unwrap_err().status(), 413);
    // One it knows may ask again: its first commit was lost.
    asks(folder(1)).unwrap();

    assert_eq!(posts(&all.team, OWNER, 3, owners(1, &[OWNER], 3)), 200);
    let gone = [listed(2, Right::Read), listed(THIEF, all.team.removed(1))];
    assert_eq!(lists(&all.team, OWNER, &gone), 200);
    // Every log is told of both: the rows there are now, and the cut.
    let owed = owed(&all.team);
    for n in [1, 999] {
        let bodies = owed.iter().filter(|(_, to, _)| *to == folder(n));
        let sizes: Vec<_> = bodies.map(|(.., body)| body.len()).collect();
        assert_eq!(sizes.len(), 2, "{sizes:?}");
        assert!(sizes.contains(&41));
    }
}

#[test]
fn a_list_over_1600_keys_is_refused() {
    let log = Log::new(FOLDER);
    log.make(OWNER, &[]);
    let many = |count: u32| -> Vec<Listed> {
        let named = |n: u32| {
            let mut key = [0; 32];
            key[..4].copy_from_slice(&n.to_be_bytes());
            Listed {
                key,
                right: Right::Read,
                not_after: None,
            }
        };
        (0..count).map(named).collect()
    };
    // The owner's row and the kit's count too.
    assert_eq!(lists(&log, OWNER, &many(1599)), 413);
    assert_eq!(lists(&log, OWNER, &many(1598)), 200);
}

#[test]
fn owners_needs_the_kits_signature() {
    let all = robbed();
    let good = || owners(1, &[OWNER], 3);
    // By another key, by the key it would set, and over another organisation.
    assert_eq!(posts(&all.team, OWNER, OWNER, good()), 401);
    assert_eq!(posts(&all.team, THIEF, 9, owners(1, &[THIEF], 9)), 401);
    let elsewhere = good().sign(&key(3), FOLDER).to_bytes();
    let then = all
        .team
        .call(OWNER, What::PostOwners, Method::Post, "/owners", elsewhere);
    assert_eq!(status(&then), 401);
    // Any other field changed after it was signed.
    let signed = good().sign(&key(3), ORG);
    for changed in [
        Owners {
            admins: vec![public(OWNER), public(THIEF)],
            ..signed.clone()
        },
        Owners {
            recovery: public(9),
            ..signed.clone()
        },
        Owners {
            at_ms: NOW + 1,
            ..signed.clone()
        },
    ] {
        let sent = changed.to_bytes();
        let then = all
            .team
            .call(OWNER, What::PostOwners, Method::Post, "/owners", sent);
        assert_eq!(status(&then), 401);
    }
    // The sender is an admin that stays one: not a member, not the kit, not one it leaves out.
    for n in [2, 3, 9] {
        assert_eq!(posts(&all.team, n, 3, owners(1, &[OWNER, n], 3)), 403);
    }
    assert_eq!(posts(&all.team, THIEF, 3, good()), 403);
    assert_eq!(state(&all.team, OWNER).number, 0);
    // The same key twice, and the kit as an owner, are no list.
    assert_eq!(
        posts(&all.team, OWNER, 3, owners(1, &[OWNER, OWNER], 3)),
        400
    );
    assert_eq!(posts(&all.team, OWNER, 3, owners(1, &[OWNER, 9], 9)), 400);
    assert_eq!(posts(&all.team, OWNER, 3, good()), 200);
    assert_eq!(state(&all.team, OWNER).number, 1);
}

#[test]
fn an_owners_signature_is_used_once() {
    let mut all = robbed();
    let keeps = owners(1, &[OWNER, THIEF], 3);
    assert_eq!(posts(&all.team, OWNER, 3, keeps.clone()), 200);
    assert_eq!(posts(&all.team, THIEF, 3, keeps), 409);
    assert_eq!(posts(&all.team, OWNER, 3, owners(3, &[OWNER], 3)), 409);
    // One never sent does not wait for later.
    let kept = owners(2, &[OWNER, THIEF], 3);
    all.team.now = NOW + 60_001;
    assert_eq!(posts(&all.team, THIEF, 3, kept.clone()), 401);
    all.team.now = NOW - 60_001;
    assert_eq!(posts(&all.team, THIEF, 3, kept.clone()), 401);
    all.team.now = NOW + 60_000;
    assert_eq!(posts(&all.team, OWNER, 3, kept), 200);
    // A kit that was replaced signs nothing more.
    all.team.now = NOW;
    assert_eq!(posts(&all.team, OWNER, 3, owners(3, &[OWNER], 4)), 200);
    assert_eq!(posts(&all.team, OWNER, 3, owners(4, &[OWNER], 3)), 401);
    assert_eq!(posts(&all.team, OWNER, 4, owners(4, &[OWNER], 4)), 200);
    assert_eq!(right(&all.team, 3), None);
}

#[test]
fn owners_is_taken_at_any_version() {
    let all = robbed();
    let mine = [listed(THIEF, Right::Admin)];
    let built = write(state(&all.team, OWNER).version, 1, &mine);
    // The thief writes on, and raises the epoch, between the reading and the sending.
    for epoch in 2..5 {
        let access = write(state(&all.team, OWNER).version, epoch, &mine);
        let entries = all.team.entries(THIEF, epoch, 1);
        assert_eq!(all.team.commit(THIEF, entries, Some(access)), 200);
    }
    let before = state(&all.team, OWNER);
    assert_eq!(posts(&all.team, OWNER, 3, owners(1, &[OWNER], 3)), 200);
    let after = state(&all.team, OWNER);
    assert_eq!((after.version, after.epoch), (before.version + 1, 4));
    // A list built before it is behind, whoever sends it.
    assert_eq!(all.team.commit(OWNER, Vec::new(), Some(built)), 409);
}

#[test]
fn a_folder_write_changes_no_admin_row() {
    let all = robbed();
    let team = [
        (OWNER, Some(Right::Admin)),
        (THIEF, Some(Right::Admin)),
        (3, Some(Right::Recover)),
    ];
    let same = || {
        for (n, held) in team {
            assert_eq!(right(&all.folder, n), held);
        }
    };
    same();
    let keys = [
        listed(THIEF, Right::Admin),
        listed(OWNER, all.folder.removed(1)),
        // One the folder lists keeps its right, one it does not is a reader.
        listed(2, Right::Admin),
        listed(6, Right::Admin),
        listed(9, Right::Recover),
        listed(7, Right::Write),
    ];
    assert_eq!(lists(&all.folder, THIEF, &keys), 200);
    same();
    assert_eq!(right(&all.folder, 2), Some(Right::Write));
    assert_eq!(right(&all.folder, 6), Some(Right::Read));
    assert_eq!(right(&all.folder, 9), None);
    assert_eq!(right(&all.folder, 7), Some(Right::Write));
    // The same bytes again are the resend they are.
    let version = state(&all.folder, OWNER).version;
    let again = Some(write(version - 1, 1, &keys));
    assert_eq!(all.folder.commit(THIEF, Vec::new(), again), 200);
    assert_eq!(state(&all.folder, OWNER).version, version);

    assert_eq!(posts(&all.team, OWNER, 3, owners(1, &[OWNER], 4)), 200);
    all.deliver();
    assert_eq!(right(&all.folder, THIEF), Some(Right::Read));
    assert_eq!(right(&all.folder, 4), Some(Right::Recover));
    assert_eq!(right(&all.folder, 3), None);
    assert_eq!(state(&all.folder, OWNER).number, 1);
    // What it owes for that is told, and nothing goes back and forth after.
    all.deliver();
    all.deliver();
    assert!(owed(&all.team).is_empty() && owed(&all.folder).is_empty());
}

#[test]
fn an_owner_added_or_named_is_an_admin_of_every_folder() {
    let all = Team::new();
    assert_eq!(lists(&all.team, OWNER, &[listed(6, Right::Admin)]), 200);
    all.deliver();
    assert_eq!(right(&all.folder, 6), Some(Right::Admin));
    assert_eq!(posts(&all.team, OWNER, 3, owners(1, &[OWNER, 7], 3)), 200);
    all.deliver();
    assert_eq!(right(&all.folder, 7), Some(Right::Admin));
    assert_eq!(right(&all.folder, 6), Some(Right::Read));
}

#[test]
fn a_new_folder_takes_the_teams_rows() {
    let all = robbed();
    assert_eq!(posts(&all.team, OWNER, 3, owners(1, &[OWNER, 6], 4)), 200);
    let new = Log::new(Id([8; 16]));
    let asks = |n| {
        all.team
            .atomically(|db| new_folder(db, NOW, &public(n), new.id))
            .unwrap()
    };
    for n in [THIEF, 2, 4, 9] {
        assert_eq!(asks(n).unwrap_err().status(), 403);
    }
    *new.team.borrow_mut() = asks(OWNER).ok();
    // Built before the thief was lowered, with the old kit.
    let keys = [
        listed(OWNER, Right::Admin),
        listed(THIEF, Right::Admin),
        listed(3, Right::Recover),
        listed(2, Right::Write),
    ];
    let made = new.commit(OWNER, new.entries(OWNER, 1, 1), Some(write(0, 1, &keys)));
    assert_eq!(made, 200);
    let rights = [OWNER, 6, THIEF, 4, 3, 2].map(|n| right(&new, n));
    assert_eq!(
        rights,
        [
            Some(Right::Admin),
            Some(Right::Admin),
            Some(Right::Read),
            Some(Right::Recover),
            None,
            Some(Right::Write)
        ]
    );
    assert_eq!(state(&new, OWNER).number, 1);
}

#[test]
fn a_folder_takes_the_newest_rows_only() {
    let all = robbed();
    let late = |number, version, admins: &[u8]| {
        let keys = TeamKeys {
            number,
            version,
            admins: admins.iter().map(|n| public(*n)).collect(),
            recovery: public(3),
        };
        all.folder
            .atomically(|db| take_keys(db, NOW, &keys))
            .unwrap();
    };
    assert_eq!(posts(&all.team, OWNER, 3, owners(1, &[OWNER], 3)), 200);
    all.deliver();
    let version = state(&all.team, OWNER).version;
    late(0, version, &[OWNER, THIEF]);
    late(1, version - 1, &[OWNER, THIEF]);
    late(0, version + 9, &[OWNER, THIEF]);
    assert_eq!(right(&all.folder, THIEF), Some(Right::Read));
    // A folder whose report shows other rows is told again: made with rows that were old by then,
    // it is one the push went past.
    let stale = Report {
        log: FOLDER,
        head: all.folder.head.get(),
        access_version: 9,
        readers: vec![listed(OWNER, Right::Admin), listed(THIEF, Right::Admin)],
    };
    all.team.atomically(|db| take_report(db, &stale)).unwrap();
    let told = owed(&all.team);
    let keys = TeamKeys::from_bytes(&told[0].2).unwrap();
    assert_eq!((keys.number, keys.version), (1, version));
    assert_eq!(keys.admins, [public(OWNER)]);
    assert_eq!(keys.recovery, public(3));
    // To a log that is not made there is nothing to change.
    let none = Log::new(FOLDER);
    none.atomically(|db| take_keys(db, NOW, &keys)).unwrap();
    assert_eq!(none.count("sqlite_master"), 0);
}
