//! `State`, the file `sync.db`: where each log stands, its control entries and folder, whether sync is
//! off, and the refusals that stop a log.

use std::path::{Path, PathBuf};

use brain_index::db::{self, Durability, Migrations};
use brain_sync::state::{MIGRATIONS, Place, STOP_AFTER, State, VaultFolder};
use brain_sync::{Intent, Origin};
use brain_wire::{Entry, Head, Id, Wire};
use ed25519_dalek::SigningKey;
use rusqlite::Connection;

use crate::support::{LOG, OTHER, at, open};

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

/// The vault `v` of the tests that look at no disk.
fn notes(path: &str) -> VaultFolder<'_> {
    at(Path::new("/notes"), path)
}

fn placed(vault: &str, path: &str) -> Option<Place> {
    Some(Place {
        vault: vault.into(),
        path: path.into(),
    })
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
        state.set_folder(LOG, notes("a")).unwrap();
        state.set_off(true).unwrap();
    }
    let state = open(dir.path());
    assert_eq!(state.folder(LOG).unwrap(), placed("v", "a"));
    assert!(state.is_off().unwrap());
}

/// The same folder spelled another way is the same folder.
#[test]
fn a_folder_of_another_log_is_taken_by_any_spelling() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    let real = dir.path().join("real");
    std::fs::create_dir_all(real.join("team")).unwrap();
    std::fs::create_dir(dir.path().join("x")).unwrap();
    state.set_folder(LOG, at(dir.path(), "real/team")).unwrap();
    // One with `..` has no one spelling, so it is taken whether or not it leads there. One not
    // named from the vault's root could be anywhere.
    let outside = dir.path().join("x");
    let outside = outside.to_str().unwrap();
    for path in ["x/../real/team", "gone/../elsewhere", outside] {
        let path = at(dir.path(), path);
        assert!(state.is_taken(OTHER, path).unwrap(), "{path:?}");
        assert!(state.set_folder(OTHER, path).is_err(), "{path:?}");
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&real, dir.path().join("linked")).unwrap();
        for path in ["linked/team", "linked/team/sub", "linked"] {
            let path = at(dir.path(), path);
            assert!(state.is_taken(OTHER, path).unwrap(), "{path:?}");
        }
    }
    assert!(!state.is_taken(OTHER, at(dir.path(), "x")).unwrap());
    // One held with no one spelling, which no call here records, takes everything.
    Connection::open(dir.path().join("sync.db"))
        .unwrap()
        .execute("UPDATE folders SET path = 'a/../b'", [])
        .unwrap();
    assert!(state.is_taken(OTHER, at(dir.path(), "x")).unwrap());
}

#[test]
fn the_state_is_the_sync_namespace_of_its_own_file() {
    let dir = tempfile::tempdir().unwrap();
    drop(open(dir.path()));
    let conn = Connection::open(dir.path().join("sync.db")).unwrap();
    let mut ids: Vec<String> = conn
        .prepare("SELECT id FROM schema_migrations WHERE namespace = 'sync'")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    ids.sort();
    assert_eq!(
        ids,
        [
            "0001_sync",
            "0002_state_machines",
            "0003_let_in",
            "0004_waiting",
            "0005_vault_folders"
        ]
    );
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
    state.set_folder(LOG, notes("a")).unwrap();
    state.set_folder(OTHER, notes("b")).unwrap();
    state.set_folder(LOG, notes("c")).unwrap();
    assert_eq!(state.folder(LOG).unwrap(), placed("v", "c"));
    assert_eq!(state.folders().unwrap().len(), 2);
    state.forget_folder(LOG).unwrap();
    assert_eq!(state.folder(LOG).unwrap(), None);
    assert_eq!(state.folder(OTHER).unwrap(), placed("v", "b"));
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

/// The database itself holds `stopped` to its count, whoever writes the row.
#[test]
fn a_log_is_not_stopped_below_its_count_or_running_at_it() {
    let dir = tempfile::tempdir().unwrap();
    drop(open(dir.path()));
    let conn = Connection::open(dir.path().join("sync.db")).unwrap();
    let put = |count: u32, stopped: bool| {
        conn.execute(
            "INSERT OR REPLACE INTO refusals(log, status, count, stopped) VALUES (?1, 403, ?2, ?3)",
            rusqlite::params![LOG.hex(), count, stopped],
        )
    };
    for (count, stopped) in [(1, true), (STOP_AFTER - 1, true), (STOP_AFTER, false)] {
        let refused = put(count, stopped).unwrap_err().to_string();
        assert!(refused.contains("CHECK"), "{count} {stopped}: {refused}");
    }
    put(STOP_AFTER - 1, false).unwrap();
    put(STOP_AFTER, true).unwrap();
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
        state.set_folder(log, notes(&log.hex())).unwrap();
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
        .set_folder(LOG, notes("PLAINTEXT-MARKER-OF-A-PATH"))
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
    state.set_folder(OTHER, notes("b")).unwrap();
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

#[test]
fn a_mark_never_makes_or_migrates_the_file() {
    let home = tempfile::tempdir().unwrap();
    let db = home.path().join("sync.db");
    assert!(State::open_for_mark(&db).is_err());
    assert!(!db.exists());
    // A file that lacks the table is left as it was.
    Connection::open(&db)
        .unwrap()
        .execute_batch("CREATE TABLE before (x)")
        .unwrap();
    assert!(State::open_for_mark(&db).is_err());
    let tables: i64 = Connection::open(&db)
        .unwrap()
        .query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get(0))
        .unwrap();
    assert_eq!(tables, 1);
}

/// A file made by the first step alone, as the signed demo build left it: a wipe row without a
/// phase, a log still counting refusals and one that has stopped, as the old code wrote them.
#[test]
fn a_file_made_by_the_first_step_gets_the_phase_the_held_count_and_the_edited_origin() {
    let dir = tempfile::tempdir().unwrap();
    // Stopped too early, not stopped in time.
    let [early, late, file] = [Id([21; 16]), Id([22; 16]), Id([23; 16])];
    let path = dir.path().join("sync.db");
    {
        let old = Connection::open(&path).unwrap();
        old.execute_batch(include_str!("../../migrations/0001_sync.sql"))
            .unwrap();
        old.execute_batch(
            "CREATE TABLE schema_migrations (
                 namespace TEXT NOT NULL, id TEXT NOT NULL, applied_at TEXT NOT NULL,
                 PRIMARY KEY (namespace, id)
             );
             INSERT INTO schema_migrations VALUES ('sync', '0001_sync', '2026-12-20T00:00:00Z');",
        )
        .unwrap();
        old.execute(
            "INSERT INTO wipes(log, removal_seq, deleted) VALUES (?1, 7, 2)",
            [LOG.hex()],
        )
        .unwrap();
        old.execute(
            "INSERT INTO refusals(log, status, count, stopped)
             VALUES (?1, 403, 4, 0), (?2, 403, 5, 1), (?3, 403, 4, 1), (?4, 403, 5, 0)",
            [LOG, OTHER, early, late].map(|log| log.hex()),
        )
        .unwrap();
        old.execute(
            "INSERT INTO files(log, file, path, version, body_hash, body, origin, written)
             VALUES (?1, ?2, 'a.md', 3, zeroblob(32), x'6f6e65', 'Received', 1)",
            [LOG.hex(), file.hex()],
        )
        .unwrap();
    }

    let state = State::open(&path).unwrap();
    // The old row is the wipe in progress: it takes saves for its removal, and no other removal
    // starts over it.
    let running = state.wipe(LOG).unwrap().unwrap();
    assert_eq!((running.removal_seq, running.deleted), (7, 2));
    state.start_wipe(LOG, 7).unwrap();
    assert!(state.start_wipe(LOG, 8).is_err());
    state.finish_wipe(LOG, 7).unwrap();
    assert!(
        state.start_wipe(LOG, 7).is_err(),
        "a finished removal starts again"
    );
    // Both refusal rows come through as they were: one still counting, which the next refusal
    // stops, and one stopped, which another refusal leaves at its count.
    assert_eq!(state.stopped(LOG).unwrap(), None);
    assert_eq!(state.record_refusal(LOG, 403).unwrap(), 5);
    assert_eq!(state.stopped(LOG).unwrap(), Some(5));
    assert_eq!(state.stopped(OTHER).unwrap(), Some(5));
    assert_eq!(state.record_refusal(OTHER, 429).unwrap(), 5);
    let status: u16 = Connection::open(&path)
        .unwrap()
        .query_row(
            "SELECT status FROM refusals WHERE log = ?1",
            [OTHER.hex()],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(status, 403, "what stopped it");
    // Two rows that said other than their count now say what it does.
    assert_eq!(state.stopped(early).unwrap(), None);
    assert_eq!(state.stopped(late).unwrap(), Some(5));
    // The file is as it was, and may be marked as edited here.
    let row = state.file(LOG, file).unwrap().unwrap();
    assert_eq!((row.path.as_str(), row.version), ("a.md", 3));
    assert_eq!(row.body.as_deref(), Some(b"one".as_slice()));
    assert_eq!((row.origin, row.written), (Origin::Received, true));
    let edited = Intent {
        file,
        path: row.path,
        version: 4,
        body_hash: row.body_hash,
        replaces_hash: None,
        body: row.body,
        origin: Origin::Edited,
    };
    state.intend(LOG, &[edited]).unwrap();
    assert_eq!(
        state.file(LOG, file).unwrap().unwrap().origin,
        Origin::Edited
    );
}

/// The rows of the step before held where a folder was on this disk. None is carried.
#[test]
fn a_sync_db_of_the_step_before_starts_with_no_folder() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sync.db");
    let before = Migrations {
        namespace: MIGRATIONS.namespace,
        steps: &MIGRATIONS.steps[..4],
    };
    db::open(&path, &before, Durability::Full)
        .unwrap()
        .execute(
            "INSERT INTO folders(log, path) VALUES (?1, '/notes/team')",
            [LOG.hex()],
        )
        .unwrap();
    assert!(State::open(&path).unwrap().folders().unwrap().is_empty());
}

/// Two vaults may lie in one another, and where the other one is may not be known.
#[test]
fn a_folder_of_one_vault_takes_every_folder_of_another() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    let outer = at(Path::new("/x"), "sub/team");
    state.set_folder(LOG, outer).unwrap();
    let inner = VaultFolder {
        vault: "w",
        ..at(Path::new("/x/sub"), "team")
    };
    let apart = VaultFolder {
        vault: "w",
        ..at(Path::new("/y"), "elsewhere")
    };
    for other in [inner, apart] {
        assert!(state.is_taken(OTHER, other).unwrap(), "{other:?}");
        assert!(state.set_folder(OTHER, other).is_err(), "{other:?}");
    }
    // Nor does the log that holds it go over to another vault.
    let moved = VaultFolder {
        vault: "w",
        ..outer
    };
    assert!(state.set_folder(LOG, moved).is_err());

    state.forget_folder(LOG).unwrap();
    state.set_folder(OTHER, inner).unwrap();
    assert!(state.folders_of("v").unwrap().is_empty());
    let held = state.folders_of("w").unwrap();
    assert_eq!(held, [(OTHER, PathBuf::from("team"))]);
    assert_eq!(state.folder(OTHER).unwrap(), placed("w", "team"));
}

#[test]
fn a_folder_is_kept_by_its_path_in_the_vault_with_one_separator() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    let conn = Connection::open(dir.path().join("sync.db")).unwrap();
    let kept = || -> String {
        conn.query_row("SELECT path FROM folders", [], |r| r.get(0))
            .unwrap()
    };
    state.set_folder(LOG, notes("./team//plans/")).unwrap();
    assert_eq!(kept(), "team/plans");
    // Named with this system's own separator.
    let named = Path::new("team").join("more");
    let named = VaultFolder {
        path: &named,
        ..notes("")
    };
    state.set_folder(LOG, named).unwrap();
    assert_eq!(kept(), "team/more");
}

#[test]
fn the_whole_vault_is_a_folder_and_takes_all_that_is_in_it() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    state.set_folder(LOG, notes("")).unwrap();
    assert_eq!(state.folder(LOG).unwrap(), placed("v", ""));
    assert!(state.is_taken(OTHER, notes("team")).unwrap());
}

#[test]
fn a_folder_with_no_vault_or_no_name_that_can_be_kept_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    let nowhere = VaultFolder {
        vault: "",
        ..notes("team")
    };
    assert!(state.set_folder(LOG, nowhere).is_err());
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let unreadable = Path::new(std::ffi::OsStr::from_bytes(b"team\xff"));
        let unreadable = VaultFolder {
            path: unreadable,
            ..notes("")
        };
        assert!(state.set_folder(LOG, unreadable).is_err());
    }
    assert!(state.folders().unwrap().is_empty());
}

#[test]
fn a_sync_db_that_is_not_there_is_not_made_by_opening_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sync.db");
    assert!(State::open_existing(&path).unwrap().is_none());
    assert!(!path.exists());
    State::open(&path).unwrap().set_off(true).unwrap();
    let state = State::open_existing(&path).unwrap().expect("there");
    assert!(state.is_off().unwrap());
}
