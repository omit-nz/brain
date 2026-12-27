//! The keyed store: a database SQLCipher encrypts under a key held in no file.

use std::fs;
use std::path::Path;

use brain_index::db::{self, Durability, Migrations};

const KEY: [u8; 32] = [0x5a; 32];
const OTHER: [u8; 32] = [0xa5; 32];

const STEPS: &Migrations = &Migrations {
    namespace: "keyed_test",
    steps: &[
        ("0001", "CREATE TABLE heron_sightings (place TEXT)"),
        ("0002", "ALTER TABLE heron_sightings ADD COLUMN seen TEXT"),
    ],
};

fn holds(bytes: &[u8], text: &str) -> bool {
    bytes.windows(text.len()).any(|w| w == text.as_bytes())
}

/// Every file in `dir`, its name and its bytes.
fn files(dir: &Path) -> Vec<(String, Vec<u8>)> {
    fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            let name = e.file_name().to_string_lossy().into_owned();
            (name, fs::read(e.path()).unwrap())
        })
        .collect()
}

#[test]
fn a_keyed_store_is_unreadable_without_its_key() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keyed.db");
    let conn = db::open_keyed(&path, STEPS, &KEY).unwrap();
    conn.execute(
        "INSERT INTO heron_sightings (place) VALUES ('the mill pond')",
        [],
    )
    .unwrap();

    // While the store is open its rows are in the log, so the log is looked at too.
    let written = files(dir.path());
    assert!(
        written
            .iter()
            .any(|(n, b)| n.ends_with("-wal") && !b.is_empty()),
        "no log to look at"
    );
    for (name, bytes) in &written {
        // The shared-memory file is an index of page numbers, and holds no text.
        for text in ["SQLite format 3", "CREATE TABLE", "heron", "mill pond"] {
            assert!(!holds(bytes, text), "{name} holds {text}");
        }
    }
    drop(conn);
    assert!(db::open(&path, STEPS, Durability::Normal).is_err());

    let again = db::open_keyed(&path, STEPS, &KEY).unwrap();
    let place: String = again
        .query_row("SELECT place FROM heron_sightings", [], |r| r.get(0))
        .unwrap();
    assert_eq!(place, "the mill pond");
}

/// The statement that keeps a writer's log does not run on a keyed store, before its key or after.
#[test]
fn a_keyed_store_keeps_no_log_at_its_last_close() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keyed.db");
    drop(db::open_keyed(&path, STEPS, &KEY).unwrap());
    let names: Vec<String> = files(dir.path())
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(names, ["keyed.db"]);
}

#[test]
fn a_short_key_leaves_no_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keyed.db");
    let err = db::open_keyed(&path, STEPS, &KEY[..31]).unwrap_err();
    assert!(format!("{err:#}").contains("32 bytes"), "{err:#}");
    assert!(files(dir.path()).is_empty());
}

#[test]
fn a_wrong_key_is_an_error_naming_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keyed.db");
    drop(db::open_keyed(&path, STEPS, &KEY).unwrap());

    let refused = |key: &[u8]| format!("{:#}", db::open_keyed(&path, STEPS, key).unwrap_err());
    let wrong = refused(&OTHER);
    assert!(wrong.contains(&path.display().to_string()), "{wrong}");
    assert!(wrong.contains("the key does not open it"), "{wrong}");
    assert!(!wrong.to_lowercase().contains("a5a5"), "{wrong}");

    // A key of the wrong length is refused, not padded or cut.
    let short = refused(&KEY[..31]);
    assert!(short.contains("32 bytes"), "{short}");

    drop(db::open_keyed(&path, STEPS, &KEY).unwrap());
}

#[test]
fn a_locked_store_is_not_called_a_wrong_key() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keyed.db");
    let holder = db::open_keyed(&path, STEPS, &KEY).unwrap();
    holder
        .execute_batch(
            "PRAGMA locking_mode = EXCLUSIVE;
             INSERT INTO heron_sightings (place) VALUES ('the reed bed')",
        )
        .unwrap();

    // Waits out the busy timeout before it says so.
    let said = format!("{:#}", db::open_keyed(&path, STEPS, &KEY).unwrap_err());
    assert!(said.contains("locked"), "{said}");
    assert!(!said.contains("the key does not open it"), "{said}");
}

#[test]
fn a_keyed_store_keeps_no_migration_copy() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keyed.db");
    drop(db::open_keyed(&path, &STEPS.first(1), &KEY).unwrap());
    drop(db::open_keyed(&path, STEPS, &KEY).unwrap());

    let names: Vec<String> = files(dir.path()).into_iter().map(|(n, _)| n).collect();
    assert!(
        !names.iter().any(|n| n.starts_with("keyed.db.v")),
        "{names:?}"
    );
}

#[test]
fn plain_stores_still_open() {
    let stores = [
        (brain_index::files::BRAIN, brain_index::store::MIGRATIONS),
        (brain_index::files::CACHE, db::INDEX_MIGRATIONS),
    ];
    let dir = tempfile::tempdir().unwrap();
    for (file, migrations) in stores {
        let path = dir.path().join(file);
        drop(db::open(&path, migrations, Durability::Full).unwrap());
        let conn = db::open(&path, migrations, Durability::Full).unwrap();
        // Full-text search is compiled into SQLCipher's SQLite as into the plain one.
        conn.execute_batch("CREATE VIRTUAL TABLE temp.probe USING fts5(body)")
            .unwrap();
        drop(conn);
        let head = fs::read(&path).unwrap();
        assert!(
            head.starts_with(b"SQLite format 3\0"),
            "{file} is not plain"
        );
    }
    let cipher: Option<String> = db::open_memory()
        .unwrap()
        .query_row("PRAGMA cipher_version", [], |r| r.get(0))
        .ok();
    assert!(cipher.is_some(), "this build of SQLite has no cipher");
}
