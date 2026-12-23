//! `State`, the file `sync.db`: where each log stands, its control entries and folder, whether sync is
//! off, and the refusals that stop a log.

use std::path::Path;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use brain_sync::state::{MIGRATIONS, STOP_AFTER, State};
use brain_wire::{Entry, Head, Id, Wire};
use ed25519_dalek::SigningKey;
use rusqlite::Connection;

use crate::support::{LOG, OTHER, open};

fn entry(log: Id, seq: u64) -> Entry {
    other_entry(log, seq, seq as u8)
}

/// An entry of `log` at `seq` whose payload, and so whose bytes and hash, is `payload`'s.
fn other_entry(log: Id, seq: u64, payload: u8) -> Entry {
    let mut entry = Entry {
        suite: brain_wire::SUITE,
        org: Id([7; 16]),
        log,
        seq,
        prev: [seq as u8; 32],
        epoch: 1,
        author: [0; 32],
        blobs: vec![],
        payload: vec![payload; 4],
        signature: [0; 64],
    };
    entry.sign(&SigningKey::from_bytes(&[5; 32]));
    entry
}

fn head(seq: u64, byte: u8) -> Head {
    Head {
        seq,
        hash: [byte; 32],
    }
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
    state.raise_high_water(LOG, head(9, 1)).unwrap();
    state.set_cursor(LOG, 8).unwrap();
    state.set_cursor(LOG, 4).unwrap();
    assert_eq!(state.cursor(LOG).unwrap(), 8);
    assert_eq!(state.cursor(OTHER).unwrap(), 0);
}

/// A cursor past every head seen is a log applied further than it is known to go.
#[test]
fn the_cursor_does_not_pass_the_high_water() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    assert!(state.set_cursor(LOG, 1).is_err(), "no head seen yet");
    state.raise_high_water(LOG, head(2, 1)).unwrap();
    assert!(state.set_cursor(LOG, 3).is_err());
    assert_eq!(state.cursor(LOG).unwrap(), 0);
    state.set_cursor(LOG, 2).unwrap();
    assert_eq!(state.cursor(LOG).unwrap(), 2);
    assert!(
        state.set_cursor(OTHER, 1).is_err(),
        "another log's head does not count"
    );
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

#[test]
fn a_stopped_log_stays_stopped_whatever_comes_next() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    for _ in 0..STOP_AFTER {
        state.record_refusal(LOG, 403).unwrap();
    }
    assert_eq!(state.stopped(LOG).unwrap(), Some(5));
    // Another refusal does not start the count again, and the count that stopped it stays.
    assert_eq!(state.record_refusal(LOG, 429).unwrap(), 5);
    assert_eq!(state.stopped(LOG).unwrap(), Some(5));
    assert_eq!(state.record_refusal(LOG, 403).unwrap(), 5);
    state.restart(LOG).unwrap();
    assert_eq!(state.stopped(LOG).unwrap(), None);
}

#[test]
fn a_different_entry_at_a_held_sequence_is_not_taken() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    assert!(state.put_control(&entry(LOG, 2)).unwrap());
    assert!(
        state.put_control(&entry(LOG, 2)).unwrap(),
        "the same bytes again are the same entry"
    );
    let changed = other_entry(LOG, 2, 99);
    assert!(
        !state.put_control(&changed).unwrap(),
        "the caller is told the relay changed history"
    );
    assert_eq!(
        state.control(LOG).unwrap()[0].to_bytes(),
        entry(LOG, 2).to_bytes()
    );
}

#[test]
fn a_different_hash_at_the_high_water_is_not_taken() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    state.raise_high_water(LOG, head(5, 1)).unwrap();
    state.raise_high_water(LOG, head(5, 2)).unwrap();
    assert_eq!(state.high_water(LOG).unwrap(), Some(head(5, 1)));
}

/// An unwritten row of a file, as `intend` leaves it, put in through a second connection.
fn unwritten_row(dir: &Path, version: i64, written: i64) {
    let conn = Connection::open(dir.join("sync.db")).unwrap();
    conn.execute(
        "INSERT INTO files(log, file, path, version, body_hash, origin, written)
         VALUES (?1, ?2, 'a.md', ?3, zeroblob(32), 'Received', ?4)
         ON CONFLICT(log, file) DO UPDATE SET written = excluded.written",
        rusqlite::params![LOG.hex(), OTHER.hex(), version, written],
    )
    .unwrap();
}

#[test]
fn the_cursor_does_not_pass_a_file_that_is_not_on_disk_yet() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    state.raise_high_water(LOG, head(9, 1)).unwrap();
    unwritten_row(dir.path(), 3, 0);
    state.set_cursor(LOG, 2).unwrap();
    assert!(state.set_cursor(LOG, 3).is_err());
    assert!(state.set_cursor(LOG, 9).is_err());
    assert_eq!(state.cursor(LOG).unwrap(), 2);
    unwritten_row(dir.path(), 3, 1);
    state.set_cursor(LOG, 3).unwrap();
    assert_eq!(state.cursor(LOG).unwrap(), 3);
}

#[test]
fn a_log_is_forgotten_whole_and_a_fork_is_driven_out() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    for log in [LOG, OTHER] {
        state.raise_high_water(log, head(5, 1)).unwrap();
        state.set_cursor(log, 4).unwrap();
        state.put_control(&entry(log, 1)).unwrap();
        state.set_folder(log, Path::new("/notes/a")).unwrap();
    }
    unwritten_row(dir.path(), 3, 1);
    // The relay now serves another entry at seq 5: a fork the person resets.
    state.raise_high_water(LOG, head(5, 2)).unwrap();
    assert_eq!(state.high_water(LOG).unwrap(), Some(head(5, 1)));
    state.forget_log(LOG).unwrap();
    assert_eq!(state.high_water(LOG).unwrap(), None);
    assert_eq!(state.cursor(LOG).unwrap(), 0);
    assert!(state.control(LOG).unwrap().is_empty());
    let rows = |log: Id| -> i64 {
        Connection::open(dir.path().join("sync.db"))
            .unwrap()
            .query_row(
                "SELECT count(*) FROM files WHERE log = ?1",
                [log.hex()],
                |r| r.get(0),
            )
            .unwrap()
    };
    assert_eq!(rows(LOG), 0);
    // The folder stays where it is: `reset` sets it aside itself.
    assert!(state.folder(LOG).unwrap().is_some());
    state.raise_high_water(LOG, head(5, 2)).unwrap();
    assert_eq!(state.high_water(LOG).unwrap(), Some(head(5, 2)));
    // Another log is not touched.
    assert_eq!(state.high_water(OTHER).unwrap(), Some(head(5, 1)));
    assert_eq!(state.cursor(OTHER).unwrap(), 4);
    assert_eq!(state.control(OTHER).unwrap().len(), 1);
}

/// What a file holds, which a second connection reading the database does not let go of.
fn wal_text(dir: &Path) -> Vec<u8> {
    std::fs::read(dir.join("sync.db-wal")).unwrap_or_default()
}

#[test]
fn the_write_ahead_log_is_emptied_of_a_deleted_path_or_the_caller_is_told() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    let marker = b"PLAINTEXT-MARKER-OF-A-PATH";
    state
        .set_folder(LOG, Path::new("/notes/PLAINTEXT-MARKER-OF-A-PATH"))
        .unwrap();
    state.forget_folder(LOG).unwrap();
    assert!(
        wal_text(dir.path())
            .windows(marker.len())
            .any(|w| w == marker)
    );
    // A reader holding a snapshot keeps the log: the text is still in it, and `forget_wal` says so.
    let reader = Connection::open(dir.path().join("sync.db")).unwrap();
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM folders;")
        .unwrap();
    state.set_folder(OTHER, Path::new("/notes/b")).unwrap();
    let held = state.forget_wal();
    assert!(
        held.is_err()
            || !wal_text(dir.path())
                .windows(marker.len())
                .any(|w| w == marker),
        "forget_wal returned Ok with the text still in the write-ahead log"
    );
    reader.execute_batch("COMMIT").unwrap();
    state.forget_wal().unwrap();
    assert!(
        !wal_text(dir.path())
            .windows(marker.len())
            .any(|w| w == marker)
    );
}

/// Whether a checkpoint of the file behind `conn` answered busy.
fn checkpoint_busy(conn: &Connection, mode: &str) -> bool {
    conn.query_row(&format!("PRAGMA wal_checkpoint({mode})"), [], |r| {
        r.get::<_, i64>(0)
    })
    .unwrap()
        != 0
}

/// Starts a checkpoint of `path` that is still running when this returns, and lasts until
/// `reader` ends half a second later.
fn hold_checkpoint(path: &Path, reader: Connection) -> JoinHandle<()> {
    let other = Connection::open(path).unwrap();
    let probe = Connection::open(path).unwrap();
    let checkpoint = std::thread::spawn(move || while checkpoint_busy(&other, "TRUNCATE") {});
    // A passive checkpoint waits for nothing, so it is busy only once the other one runs.
    while !checkpoint_busy(&probe, "PASSIVE") {}
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        drop(reader);
        checkpoint.join().unwrap();
    })
}

/// SQLite answers busy at once, past the busy handler, while another checkpoint runs.
#[test]
fn forget_wal_waits_out_another_checkpoint() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    let marker = b"PLAINTEXT-MARKER-OF-A-PATH";
    state
        .set_folder(LOG, Path::new("/notes/PLAINTEXT-MARKER-OF-A-PATH"))
        .unwrap();
    let path = dir.path().join("sync.db");
    let reader = Connection::open(&path).unwrap();
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM folders;")
        .unwrap();
    state.forget_folder(LOG).unwrap();
    let held = hold_checkpoint(&path, reader);
    let started = Instant::now();

    let done = state.forget_wal();

    // Sooner than the busy timeout: it asked again, and stopped once the log was clear.
    assert!(started.elapsed() < Duration::from_secs(5));
    held.join().unwrap();
    done.unwrap();
    assert!(
        !wal_text(dir.path())
            .windows(marker.len())
            .any(|w| w == marker)
    );
}

#[test]
fn the_hook_that_marks_a_write_does_not_wait_for_a_busy_file() {
    let dir = tempfile::tempdir().unwrap();
    drop(open(dir.path()));
    // A first sync holding the write lock.
    let busy = Connection::open(dir.path().join("sync.db")).unwrap();
    busy.execute_batch("BEGIN IMMEDIATE").unwrap();
    let started = std::time::Instant::now();
    let state = State::open_for_mark(&dir.path().join("sync.db")).unwrap();
    assert!(state.set_off(true).is_err());
    assert!(
        started.elapsed() < std::time::Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    busy.execute_batch("COMMIT").unwrap();
    state.set_off(true).unwrap();
}
