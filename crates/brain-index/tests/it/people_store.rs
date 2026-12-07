use std::fs;
use std::path::Path;
use std::time::Duration;

use brain_index::db::{self, Durability, Newer};
use brain_index::files;
use brain_index::store::{MIGRATIONS, Store, Updating};
use rusqlite::Connection;

const BRIEF: Duration = Duration::from_millis(300);

fn at_schema(data: &Path, schema: usize) -> Connection {
    let path = data.join(files::STORE);
    drop(db::open(&path, &MIGRATIONS[..schema], Durability::Full).unwrap());
    Connection::open(path).unwrap()
}

fn current(data: &Path) -> Connection {
    at_schema(data, MIGRATIONS.len())
}

fn refusal(data: &Path) -> anyhow::Error {
    Store::open_current(data, BRIEF).err().expect("refused")
}

#[test]
fn people_tables_have_a_text_primary_key() {
    let data = tempfile::tempdir().unwrap();
    let conn = current(data.path());
    for table in ["people", "person_names", "person_facts"] {
        let keys: Vec<String> = conn
            .prepare(&format!(
                "SELECT type FROM pragma_table_info('{table}') WHERE pk > 0"
            ))
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(keys, ["TEXT"], "{table}");
    }
}

#[test]
fn a_fact_state_is_declined_or_granted_and_its_time_has_a_fixed_width() {
    let data = tempfile::tempdir().unwrap();
    let conn = current(data.path());
    conn.execute_batch(
        "INSERT INTO people VALUES ('p', 'Ana Example', 'person', 'source', '2026-01-01T00:00:00Z')",
    )
    .unwrap();
    let fact = |id: &str, state: &str, at: &str| {
        conn.execute(
            "INSERT INTO person_facts(id, person, scope, source, state, at)
             VALUES (?1, 'p', 'record', 'meet', ?2, ?3)",
            [id, state, at],
        )
    };
    assert!(fact("a", "declined", "2026-01-01T00:00:00Z").is_ok());
    assert!(fact("b", "maybe", "2026-01-01T00:00:00Z").is_err());
    assert!(fact("c", "declined", "2026-01-01T00:00:00.5Z").is_err());
}

#[test]
fn a_missing_store_is_not_made() {
    let data = tempfile::tempdir().unwrap();
    assert!(refusal(data.path()).is::<Updating>());
    assert!(!data.path().join(files::STORE).exists());
}

#[test]
fn a_store_behind_is_not_migrated() {
    let data = tempfile::tempdir().unwrap();
    drop(at_schema(data.path(), 2));
    let before = fs::read(data.path().join(files::STORE)).unwrap();
    assert!(refusal(data.path()).is::<Updating>());
    assert_eq!(fs::read(data.path().join(files::STORE)).unwrap(), before);
    assert!(!data.path().join("store.db.v2").exists());
}

#[test]
fn a_newer_store_is_refused() {
    let data = tempfile::tempdir().unwrap();
    current(data.path())
        .execute(
            "UPDATE meta SET value = '99' WHERE key = 'schema_version'",
            [],
        )
        .unwrap();
    assert!(refusal(data.path()).is::<Newer>());
}

#[test]
fn a_store_held_exclusively_is_refused_as_busy() {
    let data = tempfile::tempdir().unwrap();
    let holder = current(data.path());
    holder
        .execute_batch(
            "PRAGMA locking_mode = EXCLUSIVE; INSERT INTO meta(key, value) VALUES ('held', '1');",
        )
        .unwrap();
    let refused = refusal(data.path());
    let busy = refused
        .chain()
        .filter_map(|e| e.downcast_ref::<rusqlite::Error>())
        .any(|e| e.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy));
    assert!(busy, "{refused:#}");
}

#[test]
fn an_open_reads_through_a_held_write() {
    let data = tempfile::tempdir().unwrap();
    let writer = current(data.path());
    writer
        .execute_batch("BEGIN IMMEDIATE; INSERT INTO meta(key, value) VALUES ('held', '1');")
        .unwrap();
    let store = Store::open_current(data.path(), BRIEF).unwrap();
    assert_eq!(store.meta("held").unwrap(), None);
}

/// Telling, lifting and copying a no are rows in the people tables of schema 3: no migration.
#[test]
fn the_store_stays_at_schema_3() {
    assert_eq!(MIGRATIONS.len(), 3);
}

#[test]
fn a_meta_cleared_only_if_unchanged_keeps_what_was_written_since() {
    let data = tempfile::tempdir().unwrap();
    drop(current(data.path()));
    let store = Store::open_current(data.path(), BRIEF).unwrap();
    store.set_meta("k", "one").unwrap();
    store.set_meta("k", "two").unwrap();
    store.clear_meta_if("k", "one").unwrap();
    assert_eq!(store.meta("k").unwrap().as_deref(), Some("two"));
    store.clear_meta_if("k", "two").unwrap();
    assert_eq!(store.meta("k").unwrap().as_deref(), Some(""));
}
