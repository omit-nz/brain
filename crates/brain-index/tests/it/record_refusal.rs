//! `record_refusal`: whether the record, as a whole, lets a door read a file straight off the disk
//! for a model.

use std::fs;
use std::path::{Path, PathBuf};

use brain_index::record_refusal;
use rusqlite::config::DbConfig;

use super::Fixture;

const NEWER: &str = "a newer brain made the record of your notes, so this one reads no file \
                     straight from disk for an AI model: update brain";
const UNREAD: &str = "brain cannot read the record of your notes, which a newer brain may have \
                      made, so it reads no file straight from disk for an AI model: update brain";
const RATE: &str = "suppliers/rate.md";

fn data(f: &Fixture) -> PathBuf {
    f.store_db().parent().unwrap().to_path_buf()
}

/// A florist's note and a law firm's, read by a pass.
fn recorded() -> Fixture {
    let f = Fixture::new();
    f.put(RATE, "quokka rate\n");
    f.put("retainers/terms.md", "quokka terms #no-ai\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    f
}

/// What the record says once `sql` has run on it.
fn after(f: &Fixture, sql: &str) -> Option<&'static str> {
    f.store().execute_batch(sql).unwrap();
    record_refusal(&data(f))
}

#[test]
fn a_record_of_lists_this_brain_can_judge_refuses_nothing() {
    let f = recorded();
    assert_eq!(record_refusal(&data(&f)), None);
    let no_verdict = "UPDATE notes SET filters = NULL WHERE path = 'suppliers/rate.md'";
    assert_eq!(after(&f, no_verdict), None);
    // One from before the column keeps no list.
    assert_eq!(after(&f, "ALTER TABLE notes DROP COLUMN filters"), None);
    // And before a pass there is no record.
    assert_eq!(record_refusal(&data(&Fixture::new())), None);
}

#[test]
fn an_unknown_filter_in_any_row_refuses_a_gone_notes_and_another_vaults_too() {
    let f = recorded();
    let other = tempfile::tempdir().unwrap();
    fs::write(other.path().join("open.md"), "quokka\n").unwrap();
    let mut idx = f.index();
    let other = brain_note::Vault::open(other.path()).unwrap();
    idx.reindex(&other, super::now()).unwrap();
    drop(idx);
    let gone = format!(
        "UPDATE notes SET here = 0, filters = '[\"no-ai\",\"another\"]' WHERE path = '{RATE}'"
    );
    assert_eq!(after(&f, &gone), Some(NEWER));
}

#[test]
fn what_cannot_be_read_refuses() {
    for list in ["'nonsense'", "x'00'"] {
        let f = recorded();
        let set = format!("UPDATE notes SET filters = {list} WHERE path = '{RATE}'");
        assert_eq!(after(&f, &set), Some(UNREAD), "{list}");
    }
    let dir = tempfile::tempdir().unwrap();
    let record = dir.path().join(brain_index::files::BRAIN);
    fs::write(&record, "not a database\n".repeat(100)).unwrap();
    assert_eq!(record_refusal(dir.path()), Some(UNREAD));
    // A folder where the record would be.
    fs::remove_file(&record).unwrap();
    fs::create_dir(&record).unwrap();
    assert_eq!(record_refusal(dir.path()), Some(UNREAD));
}

/// Unix only: Windows calls a path under a file not found, which is no record.
#[cfg(unix)]
#[test]
fn a_data_folder_that_cannot_be_looked_into_refuses() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    fs::write(&file, "").unwrap();
    assert_eq!(record_refusal(&file), Some(UNREAD));
}

/// The record may be a newer brain's: asking it leaves its file and its log as they were.
#[test]
fn asking_does_not_checkpoint_the_record() {
    let f = recorded();
    let conn = f.store();
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
        .unwrap();
    conn.execute(
        "UPDATE notes SET filters = '[\"another\"]' WHERE path = ?1",
        [RATE],
    )
    .unwrap();
    drop(conn);
    let beside = |side: &str| {
        let mut at = f.store_db().into_os_string();
        at.push(side);
        fs::read(Path::new(&at)).ok()
    };
    let held = || (fs::read(f.store_db()).unwrap(), beside("-wal"));
    let before = held();
    assert!(before.1.as_ref().is_some_and(|log| !log.is_empty()));
    assert_eq!(record_refusal(&data(&f)), Some(NEWER));
    assert!(held() == before, "the record changed");
}

#[cfg(unix)]
#[test]
fn a_link_to_no_record_refuses() {
    let dir = tempfile::tempdir().unwrap();
    let record = dir.path().join(brain_index::files::BRAIN);
    std::os::unix::fs::symlink(dir.path().join("nowhere"), &record).unwrap();
    assert_eq!(record_refusal(dir.path()), Some(UNREAD));
}

/// Closing any handle on a file drops every POSIX lock the process holds on it, so asking reads
/// the record through SQLite alone: whoever here has it open keeps another process off it.
#[cfg(unix)]
#[test]
fn asking_leaves_this_processs_lock_on_the_record() {
    let f = recorded();
    let held = f.store();
    held.execute_batch("BEGIN; SELECT count(*) FROM notes")
        .unwrap();
    assert_eq!(record_refusal(&data(&f)), None);
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["record_refusal::exclusive_child", "--exact", "--ignored"])
        .env("BRAIN_TEST_RECORD", f.store_db())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&child.stdout);
    assert!(
        child.status.success() && said.contains("1 passed"),
        "{said}"
    );
}

#[cfg(unix)]
#[test]
#[ignore = "run by asking_leaves_this_processs_lock_on_the_record"]
fn exclusive_child() {
    let record = std::env::var_os("BRAIN_TEST_RECORD").unwrap();
    let conn = rusqlite::Connection::open(record).unwrap();
    conn.busy_timeout(std::time::Duration::ZERO).unwrap();
    let taken = conn.execute_batch("PRAGMA locking_mode = EXCLUSIVE; SELECT count(*) FROM notes");
    assert_eq!(
        taken.err().and_then(|e| e.sqlite_error_code()),
        Some(rusqlite::ErrorCode::DatabaseBusy),
        "another process took the record from under this one"
    );
}
