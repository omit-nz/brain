//! Migrations are known by name within their namespace: a file from before names gets its names
//! without running its steps again, a step this brain does not know is from a newer one, and a
//! namespace sharing a file with another leaves the other's steps alone.

use std::path::Path;

use brain_index::db::{self, Durability, Migrations, Newer};
use brain_index::store::Updating;
use rusqlite::Connection;

/// Every first step makes `meta` bare, as brain's own do, so running one twice fails.
const A1: &str = "CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL); CREATE TABLE a(x);";
const A2: &str = "CREATE TABLE a2(x);";
const A3: &str = "CREATE TABLE a3(x);";

const TWO: &Migrations = &Migrations {
    namespace: "a",
    steps: &[("0001_a", A1), ("0002_a", A2)],
};
const THREE: &Migrations = &Migrations {
    namespace: "a",
    steps: &[("0001_a", A1), ("0002_a", A2), ("0003_a", A3)],
};
const B: &Migrations = &Migrations {
    namespace: "b",
    steps: &[("0001_b", "CREATE TABLE b(x);")],
};

/// A file as a brain before names left it: the first `k` steps run and their count in `meta`.
fn before_names(path: &Path, steps: &[&str], k: usize) {
    let conn = Connection::open(path).unwrap();
    for sql in steps {
        conn.execute_batch(sql).unwrap();
    }
    conn.execute(
        "INSERT INTO meta(key, value) VALUES ('schema_version', ?1)",
        [k.to_string()],
    )
    .unwrap();
    conn.execute("INSERT INTO a(x) VALUES ('kept')", [])
        .unwrap();
}

fn sql(path: &Path) -> Connection {
    Connection::open(path).unwrap()
}

fn names(path: &Path, namespace: &str) -> Vec<String> {
    let conn = sql(path);
    let mut stmt = conn
        .prepare("SELECT id FROM schema_migrations WHERE namespace = ?1 ORDER BY id")
        .unwrap();
    stmt.query_map([namespace], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn count(path: &Path) -> String {
    sql(path)
        .query_row(
            "SELECT value FROM meta WHERE key = 'schema_version'",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

fn has_table(path: &Path, name: &str) -> bool {
    sql(path)
        .query_row(
            "SELECT count(*) > 0 FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [name],
            |r| r.get(0),
        )
        .unwrap()
}

fn kept_copies(dir: &Path) -> Vec<String> {
    let mut found: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.starts_with("t.db.v"))
        .collect();
    found.sort();
    found
}

#[test]
fn a_file_from_before_names_gets_its_names_without_running_its_steps_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    before_names(&path, &[A1, A2], 2);
    db::open(&path, TWO, Durability::Normal).unwrap();
    assert_eq!(names(&path, "a"), ["0001_a", "0002_a"]);
    assert_eq!(count(&path), "2");
    let kept: String = sql(&path)
        .query_row("SELECT x FROM a", [], |r| r.get(0))
        .unwrap();
    assert_eq!(kept, "kept");
}

#[test]
fn a_file_from_before_names_runs_only_the_steps_it_lacks() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    before_names(&path, &[A1], 1);
    db::open(&path, TWO, Durability::Normal).unwrap();
    assert!(has_table(&path, "a2"));
    assert_eq!(names(&path, "a"), ["0001_a", "0002_a"]);
    assert_eq!(count(&path), "2");
}

#[test]
fn a_new_file_records_every_step_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    db::open(&path, TWO, Durability::Normal).unwrap();
    assert_eq!(names(&path, "a"), ["0001_a", "0002_a"]);
    assert_eq!(count(&path), "2");
}

#[test]
fn a_step_merged_in_below_one_already_run_still_runs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    const SKIPS_TWO: &Migrations = &Migrations {
        namespace: "a",
        steps: &[("0001_a", A1), ("0003_a", A3)],
    };
    db::open(&path, SKIPS_TWO, Durability::Normal).unwrap();
    db::open(&path, THREE, Durability::Normal).unwrap();
    assert!(has_table(&path, "a2"));
    assert_eq!(names(&path, "a"), ["0001_a", "0002_a", "0003_a"]);
}

#[test]
fn a_step_this_brain_does_not_know_is_from_a_newer_one() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    db::open(&path, THREE, Durability::Normal).unwrap();
    for refused in [
        db::open(&path, TWO, Durability::Normal).map(drop),
        db::open_current(&path, TWO, std::time::Duration::ZERO).map(drop),
        db::attach(&db::open_memory().unwrap(), &path, "x", TWO),
    ] {
        let err = refused.unwrap_err();
        assert!(err.is::<Newer>(), "{err:#}");
    }
}

/// The count in `meta` is what a brain before names reads to refuse a newer file, so it is every
/// step run in the file, of every namespace.
#[test]
fn the_count_is_every_step_run_in_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    before_names(&path, &[A1, A2], 2);
    db::open(&path, THREE, Durability::Normal).unwrap();
    assert_eq!(count(&path), "3");
    db::open(&path, B, Durability::Normal).unwrap();
    assert_eq!(count(&path), "4");
}

#[test]
fn a_newer_file_from_before_names_is_refused_and_left_as_it_was() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    before_names(&path, &[A1, A2, A3], 3);
    let err = db::open(&path, TWO, Durability::Normal).unwrap_err();
    assert!(err.is::<Newer>(), "{err:#}");
    assert!(!has_table(&path, "schema_migrations"));
    let err = db::open_current(&path, TWO, std::time::Duration::ZERO).unwrap_err();
    assert!(err.is::<Newer>(), "{err:#}");
}

#[test]
fn another_namespace_in_the_same_file_runs_its_own_steps() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    db::open(&path, TWO, Durability::Normal).unwrap();
    db::open(&path, B, Durability::Normal).unwrap();
    assert!(has_table(&path, "b"));
    assert_eq!(names(&path, "b"), ["0001_b"]);
    assert_eq!(count(&path), "3");
    db::open(&path, TWO, Durability::Normal).unwrap();
    db::open_current(&path, B, std::time::Duration::ZERO).unwrap();
}

#[test]
fn a_reader_waits_for_a_file_behind_and_reads_one_from_before_names_as_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let behind = dir.path().join("behind.db");
    before_names(&behind, &[A1], 1);
    let err = db::open_current(&behind, TWO, std::time::Duration::ZERO).unwrap_err();
    assert!(err.is::<Updating>(), "{err:#}");
    let err = db::attach(&db::open_memory().unwrap(), &behind, "x", TWO).unwrap_err();
    assert!(err.is::<Updating>(), "{err:#}");

    let current = dir.path().join("current.db");
    before_names(&current, &[A1, A2], 2);
    db::open_current(&current, TWO, std::time::Duration::ZERO).unwrap();
    db::attach(&db::open_memory().unwrap(), &current, "x", TWO).unwrap();
    assert!(!has_table(&current, "schema_migrations"));
}

#[test]
fn a_copy_is_kept_only_when_a_step_runs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    before_names(&path, &[A1, A2], 2);
    db::open(&path, TWO, Durability::Full).unwrap();
    assert_eq!(kept_copies(dir.path()), Vec::<String>::new());
    db::open(&path, THREE, Durability::Full).unwrap();
    assert_eq!(kept_copies(dir.path()), ["t.db.v2"]);
}

#[test]
fn a_copy_is_numbered_by_every_step_in_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    db::open(&path, TWO, Durability::Full).unwrap();
    db::open(&path, B, Durability::Full).unwrap();
    assert_eq!(kept_copies(dir.path()), ["t.db.v2"]);
    db::open(&path, THREE, Durability::Full).unwrap();
    assert_eq!(kept_copies(dir.path()), ["t.db.v2", "t.db.v3"]);
}
