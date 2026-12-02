use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use brain_index::db::{self, Durability};
use rusqlite::Connection;

const ONE: &str = "CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
                   CREATE TABLE t(x TEXT NOT NULL);
                   INSERT INTO t VALUES ('a');";
const TWO: &str = "INSERT INTO t VALUES ('b');";

fn rows(path: &Path) -> String {
    Connection::open(path)
        .unwrap()
        .query_row(
            "SELECT group_concat(x) FROM (SELECT x FROM t ORDER BY x)",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

fn copies(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(".v"))
        .collect();
    names.sort();
    names
}

fn age(path: &Path) {
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000))
        .unwrap();
}

#[test]
fn a_durable_database_syncs_fully() {
    let dir = tempfile::tempdir().unwrap();
    let sync = |name: &str, d: Durability| -> i64 {
        let conn = db::open(&dir.path().join(name), &[ONE], d).unwrap();
        conn.query_row("PRAGMA synchronous", [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(sync("full.db", Durability::Full), 2);
    assert_eq!(sync("normal.db", Durability::Normal), 1);
}

#[test]
fn a_migration_is_preceded_by_a_copy() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.db");
    drop(db::open(&path, &[ONE], Durability::Full).unwrap());
    assert_eq!(
        copies(dir.path()),
        Vec::<String>::new(),
        "a first open copies nothing"
    );
    drop(db::open(&path, &[ONE, TWO], Durability::Full).unwrap());
    assert_eq!(copies(dir.path()), ["store.db.v1"]);
    assert_eq!(rows(&dir.path().join("store.db.v1")), "a");
    assert_eq!(rows(&path), "a,b");
}

#[test]
fn the_copy_stays_in_the_process_that_migrated() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.db");
    drop(db::open(&path, &[ONE], Durability::Full).unwrap());
    drop(db::open(&path, &[ONE, TWO], Durability::Full).unwrap());
    drop(db::open(&path, &[ONE, TWO], Durability::Full).unwrap());
    assert_eq!(copies(dir.path()), ["store.db.v1"]);
}

#[test]
fn the_copy_goes_at_the_next_clean_start() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.db");
    drop(db::open(&path, &[ONE], Durability::Full).unwrap());
    drop(db::open(&path, &[ONE, TWO], Durability::Full).unwrap());
    // Written before this process started, as a copy from an earlier run is.
    age(&dir.path().join("store.db.v1"));
    drop(db::open(&path, &[ONE, TWO], Durability::Full).unwrap());
    assert_eq!(copies(dir.path()), Vec::<String>::new());
}

#[test]
fn a_left_copy_does_not_block_the_next_migration() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.db");
    drop(db::open(&path, &[ONE], Durability::Full).unwrap());
    // A run cut short left both a copy and a half-written one.
    fs::write(dir.path().join("store.db.v1"), b"old").unwrap();
    let half = format!("store.db.v1.tmp.{}", std::process::id());
    fs::write(dir.path().join(half), b"half").unwrap();
    drop(db::open(&path, &[ONE, TWO], Durability::Full).unwrap());
    assert_eq!(rows(&dir.path().join("store.db.v1")), "a");
    assert_eq!(rows(&path), "a,b");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(dir.path().join("store.db.v1"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[test]
fn open_existing_creates_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sub").join("x.db");
    let got = db::open_existing(&path, &[ONE], Durability::Full).unwrap();
    assert!(got.is_none());
    assert!(!dir.path().join("sub").exists());
}
