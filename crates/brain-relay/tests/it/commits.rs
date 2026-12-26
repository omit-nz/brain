//! `POST /entries` and the access list it carries.

use brain_relay::What;
use brain_wire::{Commit, Conflicted, Listed, MOST_KEYS, Method, Right, SIGNATURE_HEADER, Wire};

use crate::support::{FOLDER, Log, NOW, ORG, body, key, listed, status, write};

#[test]
fn the_first_commit_makes_the_log_and_its_signer_the_admin() {
    let log = Log::new(FOLDER);
    let entries = log.entries(1, 1, 1);
    let not_listed = Some(write(0, 1, &[listed(2, Right::Admin)]));
    assert_eq!(log.commit(1, entries.clone(), not_listed), 403);
    let writer = Some(write(
        0,
        1,
        &[listed(1, Right::Write), listed(2, Right::Admin)],
    ));
    assert_eq!(log.commit(1, entries.clone(), writer), 403);
    assert_eq!(log.commit(1, entries.clone(), None), 403);
    assert_eq!(log.count("entries"), 0);
    let mine = Some(write(0, 1, &[listed(1, Right::Admin)]));
    assert_eq!(log.commit(1, entries, mine), 200);
    assert_eq!(log.count("entries"), 1);
}

#[test]
fn a_first_commit_without_a_current_owners_proof_is_refused() {
    let mut log = Log::new(FOLDER);
    log.team_admin = false;
    let mine = Some(write(0, 1, &[listed(1, Right::Admin)]));
    assert_eq!(log.commit(1, log.entries(1, 1, 1), mine), 403);
    // Nor does a body that does not read tell it that there is no such log.
    let then = log.call(1, What::PostEntries, Method::Post, "/entries", vec![9]);
    assert_eq!(status(&then), 403);
    assert_eq!(log.count("sqlite_master"), 0);
}

#[test]
fn the_first_commit_of_the_team_log_needs_only_a_ticket() {
    let mut log = Log::new(ORG);
    log.team_admin = false;
    log.make(1, &[]);
    assert_eq!(log.count("entries"), 1);
}

#[test]
fn a_new_log_starts_at_epoch_one_and_version_zero() {
    let log = Log::new(FOLDER);
    let keys = [listed(1, Right::Admin)];
    assert_eq!(
        log.commit(1, log.entries(1, 2, 1), Some(write(0, 2, &keys))),
        400
    );
    assert_eq!(
        log.commit(1, log.entries(1, 1, 1), Some(write(3, 1, &keys))),
        409
    );
}

#[test]
fn only_an_admin_changes_access() {
    let log = Log::new(FOLDER);
    log.make(1, &[listed(2, Right::Write)]);
    let taken = Some(write(1, 1, &[listed(2, Right::Admin)]));
    assert_eq!(log.commit(2, Vec::new(), taken), 403);
    assert_eq!(log.commit(2, log.entries(2, 1, 1), None), 200);
}

#[test]
fn an_author_must_be_listed_with_write() {
    let log = Log::new(FOLDER);
    log.make(1, &[listed(2, Right::Read)]);
    assert_eq!(log.commit(1, log.entries(2, 1, 1), None), 403);
    assert_eq!(log.commit(1, log.entries(3, 1, 1), None), 403);
    assert_eq!(log.commit(2, log.entries(1, 1, 1), None), 403);
}

#[test]
fn an_end_past_what_the_worker_keeps_exactly_is_refused() {
    let log = Log::new(FOLDER);
    log.make(1, &[]);
    let end = |not_after| Listed {
        not_after: Some(not_after),
        ..listed(2, Right::Write)
    };
    let with = |not_after| Some(write(1, 1, &[listed(1, Right::Admin), end(not_after)]));
    assert_eq!(log.commit(1, Vec::new(), with(1 << 53)), 400);
    assert_eq!(log.commit(1, Vec::new(), with((1 << 53) - 1)), 200);
}

#[test]
fn the_last_admin_cannot_be_removed() {
    let log = Log::new(FOLDER);
    log.make(1, &[]);
    let none = Some(write(1, 1, &[listed(1, Right::Write)]));
    assert_eq!(log.commit(1, Vec::new(), none), 400);
    let expired = Listed {
        not_after: Some(NOW),
        ..listed(1, Right::Admin)
    };
    assert_eq!(
        log.commit(1, Vec::new(), Some(write(1, 1, &[expired]))),
        400
    );
    let twice = [listed(1, Right::Admin), listed(1, Right::Write)];
    assert_eq!(log.commit(1, Vec::new(), Some(write(1, 1, &twice))), 400);
}

#[test]
fn an_entry_on_a_stale_head_gets_409_with_the_head() {
    let log = Log::new(FOLDER);
    log.make(1, &[]);
    let head = log.head.get();
    let stale = log.entry(1, 1, Default::default(), b"other");
    let commit = Commit {
        entries: vec![stale],
        access: None,
    };
    let then = log.call(
        1,
        What::PostEntries,
        Method::Post,
        "/entries",
        commit.to_bytes(),
    );
    assert_eq!(status(&then), 409);
    let conflicted = Conflicted::from_bytes(&body(then)).unwrap();
    assert_eq!(conflicted, Conflicted { head, version: 1 });
}

#[test]
fn a_commit_with_one_bad_entry_writes_nothing() {
    let log = Log::new(FOLDER);
    log.make(1, &[]);
    let before = (log.count("entries"), log.count("access"));
    let mut entries = log.entries(1, 1, 2);
    entries[1].payload.push(0);
    let grant = Some(write(
        1,
        1,
        &[listed(1, Right::Admin), listed(2, Right::Write)],
    ));
    assert_eq!(log.commit(1, entries, grant.clone()), 401);
    let good = log.entries(1, 1, 1).remove(0);
    let mut head = log.head.get();
    head.extend(&good).unwrap();
    let unlisted = log.entry(9, 1, head, b"sealed");
    let gap = log.entry(1, 1, log.head.get(), b"again");
    let mut blobless = log.entry(1, 1, head, b"sealed");
    blobless.blobs.push([7; 32]);
    blobless.sign(&key(1));
    for (second, status) in [(unlisted, 403), (gap, 409), (blobless, 404)] {
        let entries = vec![good.clone(), second];
        assert_eq!(log.commit(1, entries, grant.clone()), status);
        assert_eq!((log.count("entries"), log.count("access")), before);
    }
    // Neither was the version moved.
    assert_eq!(log.commit(1, Vec::new(), grant), 200);
}

#[test]
fn an_entry_of_another_log_is_refused() {
    let log = Log::new(FOLDER);
    log.make(1, &[]);
    for (org, id) in [(ORG, ORG), (FOLDER, FOLDER)] {
        let mut entries = log.entries(1, 1, 1);
        (entries[0].org, entries[0].log) = (org, id);
        entries[0].sign(&key(1));
        assert_eq!(log.commit(1, entries, None), 400);
    }
}

#[test]
fn the_same_bytes_again_are_accepted() {
    let log = Log::new(FOLDER);
    let entries = log.entries(1, 1, 1);
    let access = Some(write(0, 1, &[listed(1, Right::Admin)]));
    assert_eq!(log.commit(1, entries.clone(), access.clone()), 200);
    assert_eq!(log.commit(1, entries.clone(), access), 200);
    assert_eq!(log.count("entries"), 1);
    // Still taken once the head has moved on.
    assert_eq!(log.commit(1, log.entries(1, 1, 1), None), 200);
    assert_eq!(log.commit(1, entries.clone(), None), 200);
    // The same entries with another list are not that commit.
    let other = [listed(1, Right::Admin), listed(2, Right::Write)];
    assert_eq!(log.commit(1, entries, Some(write(0, 1, &other))), 409);
    assert_eq!(log.count("access"), 1);
}

#[test]
fn an_entry_under_an_old_epoch_is_refused() {
    let log = Log::new(FOLDER);
    log.make(1, &[]);
    let keys = [listed(1, Right::Admin)];
    assert_eq!(log.commit(1, Vec::new(), Some(write(1, 2, &keys))), 200);
    assert_eq!(log.commit(1, log.entries(1, 1, 1), None), 409);
    assert_eq!(log.commit(1, log.entries(1, 3, 1), None), 409);
    assert_eq!(log.commit(1, log.entries(1, 2, 1), None), 200);
    // Repeating the epoch is taken, skipping one is not, and going back is stale.
    assert_eq!(log.commit(1, Vec::new(), Some(write(2, 2, &keys))), 200);
    assert_eq!(log.commit(1, Vec::new(), Some(write(3, 4, &keys))), 400);
    assert_eq!(log.commit(1, Vec::new(), Some(write(3, 1, &keys))), 409);
}

#[test]
fn a_removal_entry_under_the_outgoing_epoch_is_taken_and_a_descending_epoch_is_refused() {
    let log = Log::new(FOLDER);
    log.make(1, &[]);
    let keys = [listed(1, Right::Admin)];
    let head = log.head.get();
    let first = log.entry(1, 2, head, b"rotate");
    let mut after = head;
    after.extend(&first).unwrap();
    let back = log.entry(1, 1, after, b"late");
    assert_eq!(
        log.commit(1, vec![first, back], Some(write(1, 2, &keys))),
        409
    );
    let remove = log.entry(1, 1, head, b"remove");
    let mut after = head;
    after.extend(&remove).unwrap();
    let rotate = log.entry(1, 2, after, b"rotate");
    assert_eq!(
        log.commit(1, vec![remove, rotate], Some(write(1, 2, &keys))),
        200
    );
}

#[test]
fn a_removal_of_several_computers_is_one_commit_that_raises_the_epoch_by_one() {
    let log = Log::new(FOLDER);
    log.make(1, &[listed(2, Right::Write), listed(3, Right::Write)]);
    let before = log.rows();
    let mut head = log.head.get();
    let mut entries = log.entries(1, 1, 2);
    entries.iter().for_each(|entry| head.extend(entry).unwrap());
    let keys = [
        listed(1, Right::Admin),
        listed(2, log.removed(2)),
        listed(3, log.removed(3)),
    ];

    // One epoch for each computer is not taken, and leaves no part of the removal behind.
    let mut each = entries.clone();
    each.push(log.entry(1, 3, head, b"rotate"));
    assert_eq!(log.commit(1, each.clone(), Some(write(1, 3, &keys))), 400);
    assert_eq!(log.commit(1, each, Some(write(1, 2, &keys))), 409);
    assert_eq!((log.count("entries"), log.count("access")), (1, 3));

    entries.push(log.entry(1, 2, head, b"rotate"));
    assert_eq!(
        log.commit(1, entries.clone(), Some(write(1, 2, &keys))),
        200
    );
    assert_eq!(log.count("entries"), 4);
    assert!(log.rows() > before);
    // Both are cut at once, and a resend after a lost reply is the same commit.
    assert_eq!(log.commit(2, log.entries(2, 2, 1), None), 403);
    assert_eq!(log.commit(3, log.entries(3, 2, 1), None), 403);
    assert_eq!(log.commit(1, entries, Some(write(1, 2, &keys))), 200);
    assert_eq!(log.commit(1, log.entries(1, 2, 1), None), 200);
}

#[test]
fn an_entry_naming_a_blob_the_log_does_not_hold_is_refused() {
    let log = Log::new(FOLDER);
    log.make(1, &[]);
    let mut entries = log.entries(1, 1, 1);
    entries[0].blobs.push([7; 32]);
    entries[0].sign(&key(1));
    assert_eq!(log.commit(1, entries.clone(), None), 404);
    log.atomically(|db| brain_relay::record_blobs(db, &[[7; 32]]))
        .unwrap();
    assert_eq!(log.commit(1, entries, None), 200);
}

#[test]
fn a_stale_access_write_gets_409() {
    let log = Log::new(FOLDER);
    log.make(1, &[]);
    let keys = [listed(1, Right::Admin), listed(2, Right::Write)];
    assert_eq!(log.commit(1, Vec::new(), Some(write(1, 1, &keys))), 200);
    assert_eq!(
        log.commit(1, log.entries(1, 1, 1), Some(write(1, 1, &keys[..1]))),
        409
    );
    assert_eq!(log.count("access"), 2);
}

#[test]
fn a_failed_second_write_leaves_no_row() {
    let log = Log::new(FOLDER);
    log.make(1, &[]);
    let before = log.rows();
    let commit = Commit {
        entries: log.entries(1, 1, 2),
        access: None,
    };
    let req = log.request(1, Method::Post, "/entries", commit.to_bytes());
    log.writes_left.set(1);
    assert!(log.serve(What::PostEntries, &req).is_err());
    assert_eq!(log.rows(), before);
}

#[test]
fn an_access_write_replaces_the_whole_list() {
    let log = Log::new(FOLDER);
    log.make(1, &[listed(2, Right::Write)]);
    let keys = [listed(1, Right::Admin)];
    assert_eq!(log.commit(1, Vec::new(), Some(write(1, 1, &keys))), 200);
    assert_eq!(log.commit(2, log.entries(2, 1, 1), None), 403);
}

#[test]
fn an_expired_or_removed_key_is_refused_at_once() {
    let mut log = Log::new(FOLDER);
    let until = Listed {
        not_after: Some(NOW + 10),
        ..listed(2, Right::Write)
    };
    let gone = listed(3, log.removed(1));
    log.make(1, &[until, gone]);
    assert_eq!(log.commit(3, log.entries(3, 1, 1), None), 403);
    assert_eq!(log.commit(2, log.entries(2, 1, 1), None), 200);
    log.now = NOW + 10;
    assert_eq!(log.commit(2, log.entries(2, 1, 1), None), 403);
}

#[test]
fn a_removed_right_never_reaches_past_the_head() {
    let log = Log::new(FOLDER);
    log.make(1, &[]);
    let ahead = Right::Removed {
        until_seq: 2,
        hash: [0; 32],
    };
    let keys = [listed(1, Right::Admin), listed(2, ahead)];
    assert_eq!(log.commit(1, Vec::new(), Some(write(1, 1, &keys))), 400);
}

#[test]
fn a_replayed_nonce_is_refused() {
    let mut log = Log::new(FOLDER);
    log.make(1, &[]);
    let commit = Commit {
        entries: log.entries(1, 1, 1),
        access: None,
    };
    let req = log.request(1, Method::Post, "/entries", commit.to_bytes());
    assert_eq!(status(&log.serve(What::PostEntries, &req).unwrap()), 200);
    assert_eq!(status(&log.serve(What::PostEntries, &req).unwrap()), 401);
    assert_eq!(log.count("nonces"), 2);
    // Kept for twice the freshness window, then cleared.
    log.now = NOW + 120_001;
    assert_eq!(
        log.commit(1, Vec::new(), Some(write(1, 1, &[listed(1, Right::Admin)]))),
        200
    );
    assert_eq!(log.count("nonces"), 1);
}

#[test]
fn an_entry_over_524288_bytes_or_a_batch_over_2097152_is_413() {
    let log = Log::new(FOLDER);
    log.make(1, &[]);
    let big = log.entry(1, 1, log.head.get(), &vec![0; 524_288]);
    assert_eq!(log.commit(1, vec![big], None), 413);
    let mut head = log.head.get();
    let entries = (0..5)
        .map(|_| {
            let entry = log.entry(1, 1, head, &vec![0; 500_000]);
            head.extend(&entry).unwrap();
            entry
        })
        .collect();
    assert_eq!(log.commit(1, entries, None), 413);
}

#[test]
fn an_unsigned_or_unlisted_request_writes_nothing() {
    let log = Log::new(FOLDER);
    log.make(1, &[]);
    let before = log.rows();
    let commit = Commit {
        entries: log.entries(9, 1, 1),
        access: None,
    }
    .to_bytes();
    let mut unsigned = log.request(9, Method::Post, "/entries", commit.clone());
    unsigned
        .headers
        .retain(|(name, _)| name != SIGNATURE_HEADER);
    assert_eq!(
        status(&log.serve(What::PostEntries, &unsigned).unwrap()),
        401
    );
    let then = log.call(9, What::PostEntries, Method::Post, "/entries", commit);
    assert_eq!(status(&then), 403);
    assert_eq!(log.rows(), before);
}

#[test]
fn a_removed_right_names_the_hash_of_the_entry_it_ends_at() {
    let log = Log::new(FOLDER);
    log.make(1, &[]);
    let lie = |until_seq| {
        let right = Right::Removed {
            until_seq,
            hash: [7; 32],
        };
        Some(write(1, 1, &[listed(1, Right::Admin), listed(2, right)]))
    };
    assert_eq!(log.commit(1, Vec::new(), lie(1)), 400);
    assert_eq!(log.commit(1, log.entries(1, 1, 1), lie(2)), 400);
    assert_eq!(log.commit(1, Vec::new(), lie(0)), 400);
    let keys = [
        listed(1, Right::Admin),
        listed(2, log.removed(2)),
        listed(3, log.removed(0)),
    ];
    assert_eq!(
        log.commit(1, log.entries(1, 1, 1), Some(write(1, 1, &keys))),
        200
    );
}

#[test]
fn a_key_the_new_list_drops_writes_nothing_under_the_new_epoch_unless_it_commits() {
    let log = Log::new(FOLDER);
    log.make(1, &[listed(2, Right::Write), listed(4, Right::Admin)]);
    let keys = [listed(1, Right::Admin)];
    let theirs = log.entry(2, 2, log.head.get(), b"late");
    let drop = Some(write(1, 2, &keys));
    assert_eq!(log.commit(1, vec![theirs], drop.clone()), 403);
    // Under the outgoing epoch it stands.
    let before = log.entry(2, 1, log.head.get(), b"last");
    assert_eq!(log.commit(1, vec![before], drop), 200);
    // A computer removing itself writes the new epoch.
    let own = log.entry(1, 3, log.head.get(), b"rotate");
    let without = Some(write(2, 3, &[listed(4, Right::Admin)]));
    assert_eq!(log.commit(1, vec![own], without), 200);
}

#[test]
fn a_refused_commit_of_a_listed_key_is_not_taken_later() {
    let log = Log::new(FOLDER);
    log.make(1, &[]);
    let mut entries = log.entries(1, 1, 1);
    entries[0].blobs.push([7; 32]);
    entries[0].sign(&key(1));
    let commit = Commit {
        entries,
        access: None,
    };
    let req = log.request(1, Method::Post, "/entries", commit.to_bytes());
    assert_eq!(status(&log.serve(What::PostEntries, &req).unwrap()), 404);
    log.atomically(|db| brain_relay::record_blobs(db, &[[7; 32]]))
        .unwrap();
    assert_eq!(status(&log.serve(What::PostEntries, &req).unwrap()), 401);
}

#[test]
fn an_entry_and_a_batch_at_the_limit_are_taken() {
    let log = Log::new(FOLDER);
    log.make(1, &[]);
    let overhead = log.entry(1, 1, log.head.get(), &[]).to_bytes().len();
    let mut head = log.head.get();
    let mut entry = |len: usize| {
        let entry = log.entry(1, 1, head, &vec![0; len - overhead]);
        head.extend(&entry).unwrap();
        entry
    };
    // Four bytes count the entries and one says there is no access write.
    let last = 2_097_152 - 5 - 3 * 524_288;
    let entries = vec![entry(524_288), entry(524_288), entry(524_288), entry(last)];
    assert_eq!(log.commit(1, entries, None), 200);
    let mut entries = log.entries(1, 1, 1);
    entries[0].blobs = vec![[7; 32]; 501];
    entries[0].sign(&key(1));
    assert_eq!(log.commit(1, entries, None), 413);
}

#[test]
fn a_refused_commit_of_a_key_that_cannot_write_leaves_no_nonce() {
    let log = Log::new(FOLDER);
    log.make(1, &[listed(2, Right::Read), listed(3, Right::Recover)]);
    let kept = log.count("nonces");
    assert_eq!(log.commit(2, log.entries(2, 1, 1), None), 403);
    assert_eq!(log.commit(3, log.entries(3, 1, 1), None), 403);
    assert_eq!(log.count("nonces"), kept);
}

#[test]
fn epoch_zero_is_never_an_epoch() {
    let log = Log::new(FOLDER);
    let keys = [listed(1, Right::Admin)];
    let first = log.commit(1, log.entries(1, 1, 1), Some(write(0, 0, &keys)));
    assert_eq!(first, 400);
    log.make(1, &[]);
    assert_eq!(log.commit(1, Vec::new(), Some(write(1, 0, &keys))), 400);
}

#[test]
fn a_log_is_not_made_without_an_entry() {
    let log = Log::new(FOLDER);
    let mine = Some(write(0, 1, &[listed(1, Right::Admin)]));
    assert_eq!(log.commit(1, Vec::new(), mine), 400);
    assert_eq!(log.count("sqlite_master"), 0);
}

#[test]
fn held_entries_sent_out_of_their_order_are_not_a_resend() {
    let log = Log::new(FOLDER);
    log.make(1, &[]);
    let two = log.entries(1, 1, 2);
    assert_eq!(log.commit(1, two.clone(), None), 200);
    assert_eq!(log.commit(1, two.clone(), None), 200);
    let twice = vec![two[0].clone(), two[0].clone()];
    assert_eq!(log.commit(1, twice, None), 409);
    let swapped = vec![two[1].clone(), two[0].clone()];
    assert_eq!(log.commit(1, swapped, None), 409);
}

#[test]
fn a_list_of_more_keys_than_a_log_takes_is_refused() {
    let log = Log::new(FOLDER);
    log.make(1, &[]);
    let list = |count: usize| {
        let mut keys = vec![listed(1, Right::Admin)];
        keys.extend((1..count).map(|n| {
            let mut key = [0; 32];
            key[..8].copy_from_slice(&n.to_be_bytes());
            Listed {
                key,
                ..listed(2, Right::Read)
            }
        }));
        log.commit(1, Vec::new(), Some(write(1, 1, &keys)))
    };
    assert_eq!(list(MOST_KEYS + 1), 400);
    assert_eq!(list(MOST_KEYS), 200);
}
