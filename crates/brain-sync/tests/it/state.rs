//! `State`, the file `sync.db`: where each log stands, its control entries and folder, whether sync is
//! off, and the refusals that stop a log.

use std::path::Path;

use brain_sync::state::{MIGRATIONS, STOP_AFTER};
use brain_wire::{Entry, Head, Id, Wire};
use ed25519_dalek::SigningKey;
use rusqlite::Connection;

use crate::support::{LOG, OTHER, open};

fn entry(log: Id, seq: u64) -> Entry {
    let mut entry = Entry {
        suite: brain_wire::SUITE,
        org: Id([7; 16]),
        log,
        seq,
        prev: [seq as u8; 32],
        epoch: 1,
        author: [0; 32],
        blobs: vec![],
        payload: vec![seq as u8; 4],
        signature: [0; 64],
    };
    entry.sign(&SigningKey::from_bytes(&[5; 32]));
    entry
}

#[test]
fn a_state_keeps_what_it_was_told_across_a_reopen() {
    let dir = tempfile::tempdir().unwrap();
    {
        let state = open(dir.path());
        state.set_folder(LOG, Path::new("/notes/a")).unwrap();
        state.set_off(true).unwrap();
    }
    let state = open(dir.path());
    assert_eq!(state.folder(LOG).unwrap().unwrap(), Path::new("/notes/a"));
    assert!(state.is_off().unwrap());
}

#[test]
fn the_state_is_the_sync_namespace_of_its_own_file() {
    let dir = tempfile::tempdir().unwrap();
    drop(open(dir.path()));
    let conn = Connection::open(dir.path().join("sync.db")).unwrap();
    let ids: Vec<String> = conn
        .prepare("SELECT id FROM schema_migrations WHERE namespace = 'sync'")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(ids, ["0001_sync"]);
    assert_eq!(MIGRATIONS.namespace, "sync");
}

#[test]
fn a_high_water_mark_only_rises() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    assert_eq!(state.high_water(LOG).unwrap(), None);
    let head = |seq, byte| Head {
        seq,
        hash: [byte; 32],
    };
    state.raise_high_water(LOG, head(5, 1)).unwrap();
    state.raise_high_water(LOG, head(3, 2)).unwrap();
    assert_eq!(state.high_water(LOG).unwrap(), Some(head(5, 1)));
    state.raise_high_water(LOG, head(6, 3)).unwrap();
    assert_eq!(state.high_water(LOG).unwrap(), Some(head(6, 3)));
    assert_eq!(state.high_water(OTHER).unwrap(), None);
}

#[test]
fn an_applied_cursor_only_moves_forward() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    assert_eq!(state.cursor(LOG).unwrap(), 0);
    state.set_cursor(LOG, 8).unwrap();
    state.set_cursor(LOG, 4).unwrap();
    assert_eq!(state.cursor(LOG).unwrap(), 8);
    assert_eq!(state.cursor(OTHER).unwrap(), 0);
}

#[test]
fn control_entries_come_back_in_log_order_once_each() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    for seq in [2, 1, 3, 2] {
        state.put_control(&entry(LOG, seq)).unwrap();
    }
    state.put_control(&entry(OTHER, 1)).unwrap();
    let held = state.control(LOG).unwrap();
    assert_eq!(held.iter().map(|e| e.seq).collect::<Vec<_>>(), [1, 2, 3]);
    assert_eq!(held[0].to_bytes(), entry(LOG, 1).to_bytes());
}

#[test]
fn a_folder_is_mapped_to_one_log_and_forgotten_with_it() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    state.set_folder(LOG, Path::new("/notes/a")).unwrap();
    state.set_folder(OTHER, Path::new("/notes/b")).unwrap();
    state.set_folder(LOG, Path::new("/notes/c")).unwrap();
    assert_eq!(state.folder(LOG).unwrap().unwrap(), Path::new("/notes/c"));
    assert_eq!(state.folders().unwrap().len(), 2);
    state.forget_folder(LOG).unwrap();
    assert_eq!(state.folder(LOG).unwrap(), None);
    assert_eq!(state.folder(OTHER).unwrap().unwrap(), Path::new("/notes/b"));
}

#[test]
fn the_same_refusal_five_times_stops_a_log() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    assert_eq!(STOP_AFTER, 5);
    for n in 1..STOP_AFTER {
        assert_eq!(state.record_refusal(LOG, 403).unwrap(), n);
        assert_eq!(state.stopped(LOG).unwrap(), None);
    }
    assert_eq!(state.record_refusal(LOG, 403).unwrap(), 5);
    assert_eq!(state.stopped(LOG).unwrap(), Some(5));
    assert_eq!(state.stopped(OTHER).unwrap(), None);
    // A good answer does not start a stopped log again: only `restart` does.
    state.clear_refusals(LOG).unwrap();
    assert_eq!(state.stopped(LOG).unwrap(), Some(5));
    state.restart(LOG).unwrap();
    assert_eq!(state.stopped(LOG).unwrap(), None);
    assert_eq!(state.record_refusal(LOG, 403).unwrap(), 1);
}

#[test]
fn another_refusal_or_a_good_answer_starts_the_count_again() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    for _ in 0..4 {
        state.record_refusal(LOG, 403).unwrap();
    }
    assert_eq!(state.record_refusal(LOG, 429).unwrap(), 1);
    for _ in 0..3 {
        state.record_refusal(LOG, 429).unwrap();
    }
    state.clear_refusals(LOG).unwrap();
    assert_eq!(state.record_refusal(LOG, 429).unwrap(), 1);
    assert_eq!(state.stopped(LOG).unwrap(), None);
}

#[test]
fn sync_is_on_until_it_is_turned_off() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    assert!(!state.is_off().unwrap());
    state.set_off(true).unwrap();
    assert!(state.is_off().unwrap());
    state.set_off(false).unwrap();
    assert!(!state.is_off().unwrap());
}
