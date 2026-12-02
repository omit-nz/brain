use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use brain_index::db::{self, Durability};
use brain_index::store::{MIGRATIONS, Store, Updating};
use rusqlite::Connection;
use rusqlite::types::Value;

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

/// Every row of what a person told brain, in a fixed order, each column as SQLite holds it.
fn told(path: &Path) -> Vec<Vec<Value>> {
    let conn = Connection::open(path).unwrap();
    let queries = [
        "SELECT id, owner, confirmed, confirmed_hash, review, kept, status, status_at
         FROM notes ORDER BY id",
        "SELECT id, note FROM ids ORDER BY id",
        "SELECT id, note, at, what, old_path, new_path, file_hash, size, file_ns, who
         FROM history ORDER BY id",
        "SELECT note, title, body FROM confirmed_words ORDER BY note",
        "SELECT id, from_note, to_note, kind, by, state, at FROM supersessions ORDER BY id",
    ];
    let mut out = Vec::new();
    for q in queries {
        let mut stmt = conn.prepare(q).unwrap();
        let n = stmt.column_count();
        let rows = stmt
            .query_map([], |r| (0..n).map(|i| r.get::<_, Value>(i)).collect())
            .unwrap();
        out.extend(rows.map(Result::unwrap));
    }
    out
}

fn fixtures() -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/store");
    let mut found: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    found.sort();
    found
}

/// Loads `fixture` as the store of a fresh data folder, upgrades it with `upgrade`, and says
/// whether everything it was told is still as it was.
fn keeps_what_it_was_told(fixture: &Path, upgrade: impl FnOnce(&Path)) -> bool {
    let data = tempfile::tempdir().unwrap();
    let path = data.path().join("store.db");
    Connection::open(&path)
        .unwrap()
        .execute_batch(&fs::read_to_string(fixture).unwrap())
        .unwrap();
    let before = told(&path);
    assert!(!before.is_empty(), "{} holds rows", fixture.display());
    upgrade(data.path());
    told(&path) == before
}

#[test]
fn every_released_store_upgrades_with_what_it_was_told() {
    let fixtures = fixtures();
    assert!(!fixtures.is_empty());
    for fixture in &fixtures {
        let kept = keeps_what_it_was_told(fixture, |data| drop(Store::open(data).unwrap()));
        assert!(kept, "{} lost what it was told", fixture.display());
    }
    // The check goes red when a migration loses what was told.
    let losing: Vec<&str> = MIGRATIONS
        .iter()
        .copied()
        .chain(["UPDATE notes SET owner = NULL;"])
        .collect();
    let kept = keeps_what_it_was_told(&fixtures[0], |data| {
        drop(db::open(&data.join("store.db"), &losing, Durability::Full).unwrap())
    });
    assert!(!kept, "a migration that clears owners is caught");
}

#[test]
fn the_store_refuses_to_open_when_missing() {
    let data = tempfile::tempdir().unwrap();
    let err = Store::open(data.path()).err().expect("no store, no answer");
    assert!(err.downcast_ref::<Updating>().is_some(), "{err:#}");
    assert!(!data.path().join("store.db").exists());
}
