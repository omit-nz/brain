//! What an open does when the system is in its way: the shared memory another process still maps,
//! and an error that says what failed.

use std::path::{Path, PathBuf};

use brain_index::db::{self, Durability, Migrations};
use rusqlite::config::DbConfig;

const STEPS: &Migrations = &Migrations {
    namespace: "opening_test",
    steps: &[("0001", "CREATE TABLE heron_sightings (place TEXT)")],
};

/// The file SQLite keeps beside `path` under the ending `end`.
fn beside(path: &Path, end: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(end);
    name.into()
}

/// A process killed with a database open leaves its `-wal` and `-shm`, and Windows can let go of
/// its locks before it lets go of the shared memory. The next to open it is told by the locks that
/// it is the first, and starts the shared memory over while it is still mapped.
#[test]
fn a_database_opens_while_its_shared_memory_is_still_mapped() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mapped.db");
    let killed = db::open(&path, STEPS, Durability::Normal).unwrap();
    killed
        .execute("INSERT INTO heron_sightings VALUES ('the mill pond')", [])
        .unwrap();
    // Closed as a kill leaves it: the row is in the log alone, and both files stay.
    killed
        .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
        .unwrap();
    killed.close().unwrap();

    let file = std::fs::File::options()
        .read(true)
        .write(true)
        .open(beside(&path, "-shm"))
        .unwrap();
    assert!(file.metadata().unwrap().len() > 0, "no shared memory left");
    // SAFETY: the bytes are never read or written through the mapping.
    let mapped = unsafe { memmap2::MmapMut::map_mut(&file) }.unwrap();
    drop(file);

    let places = |conn: &rusqlite::Connection| -> i64 {
        conn.query_row("SELECT count(*) FROM heron_sightings", [], |r| r.get(0))
            .unwrap()
    };
    let next = db::open(&path, STEPS, Durability::Normal).unwrap();
    assert_eq!(places(&next), 1);
    next.execute("INSERT INTO heron_sightings VALUES ('the reed bed')", [])
        .unwrap();
    let third = db::open(&path, STEPS, Durability::Normal).unwrap();
    assert_eq!(places(&third), 2);
    drop(mapped);
}

#[test]
fn an_open_that_fails_names_the_call_the_file_and_the_systems_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("blocked.db");
    drop(db::open(&path, STEPS, Durability::Normal).unwrap());
    // SQLite cannot keep its log in a folder.
    std::fs::create_dir(beside(&path, "-wal")).unwrap();

    let said = format!(
        "{:#}",
        db::open(&path, STEPS, Durability::Normal).unwrap_err()
    );
    assert!(said.contains("PRAGMA journal_mode = WAL on"), "{said}");
    assert!(said.contains(&path.display().to_string()), "{said}");
    assert!(said.contains("(system error "), "{said}");
}

/// A migration that fails before its first step, at the copy it keeps, says which of the two it was.
#[test]
fn a_migration_copy_that_fails_is_still_named() {
    const NEXT: &Migrations = &Migrations {
        namespace: "opening_test",
        steps: &[
            ("0001", "CREATE TABLE heron_sightings (place TEXT)"),
            ("0002", "CREATE TABLE otter_sightings (place TEXT)"),
        ],
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("torn.db");
    let conn = db::open(&path, STEPS, Durability::Full).unwrap();
    conn.execute("INSERT INTO heron_sightings VALUES ('the mill pond')", [])
        .unwrap();
    let number = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, u32>(0)).unwrap() as usize;
    let size = number("PRAGMA page_size");
    let page = number("SELECT rootpage FROM sqlite_master WHERE name = 'heron_sightings'");
    drop(conn);
    // The table's one page is overwritten: the steps run still read, and the copy, which reads
    // every page, does not.
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[(page - 1) * size..page * size].fill(0xff);
    std::fs::write(&path, bytes).unwrap();

    let said = format!("{:#}", db::open(&path, NEXT, Durability::Full).unwrap_err());
    let at = path.display();
    assert!(said.starts_with(&format!("migrating {at}: ")), "{said}");
    assert!(
        said.contains(&format!("copying {at} before changing it")),
        "{said}"
    );
}
