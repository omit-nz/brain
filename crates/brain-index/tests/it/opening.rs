//! What an open does when the system is in its way: the shared memory another process still maps,
//! and an error that says what failed.

use std::path::{Path, PathBuf};

use brain_index::db::{self, Durability, Migrations};
use rusqlite::config::DbConfig;

use super::migrations::at_the_gate;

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

/// Closes `conn`, on the database at `path`, as a kill leaves it, what it wrote in the log alone and
/// both files still there, and maps the shared memory as a killed process's can still be.
fn killed_while_mapped(conn: rusqlite::Connection, path: &Path) -> memmap2::MmapMut {
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
        .unwrap();
    conn.close().unwrap();
    let file = std::fs::File::options()
        .read(true)
        .write(true)
        .open(beside(path, "-shm"))
        .unwrap();
    assert!(file.metadata().unwrap().len() > 0, "no shared memory left");
    // SAFETY: the bytes are never read or written through the mapping.
    unsafe { memmap2::MmapMut::map_mut(&file) }.unwrap()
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
    let mapped = killed_while_mapped(killed, &path);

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

/// A database attached to a connection to no file is opened with the same system calls. Nothing
/// here goes through `db` before `open_memory`, so in a process of its own, as nextest runs it, only
/// that can have put them in.
#[test]
fn a_database_is_attached_to_memory_while_its_shared_memory_is_still_mapped() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mapped.db");
    let killed = rusqlite::Connection::open(&path).unwrap();
    killed
        .execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE heron_sightings (place TEXT);
             INSERT INTO heron_sightings VALUES ('the mill pond');",
        )
        .unwrap();
    let mapped = killed_while_mapped(killed, &path);

    let conn = db::open_memory().unwrap();
    conn.execute("ATTACH DATABASE ?1 AS old", [path.to_str().unwrap()])
        .unwrap();
    let places = conn.query_row("SELECT count(*) FROM old.heron_sightings", [], |r| {
        r.get::<_, i64>(0)
    });
    assert_eq!(places.unwrap(), 1);
    drop(mapped);
}

#[test]
fn an_open_that_fails_names_the_call_the_file_and_the_systems_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("blocked.db");
    drop(db::open(&path, STEPS, Durability::Normal).unwrap());
    // SQLite cannot keep its log in a folder.
    std::fs::remove_file(beside(&path, "-wal")).unwrap();
    std::fs::create_dir(beside(&path, "-wal")).unwrap();

    let said = format!(
        "{:#}",
        db::open(&path, STEPS, Durability::Normal).unwrap_err()
    );
    assert!(said.contains("PRAGMA journal_mode = WAL on"), "{said}");
    assert!(said.contains(&path.display().to_string()), "{said}");
    // SQLite's own number for it, and never the 0 that means it kept none. On Windows any number is
    // left over from an unrelated call.
    #[cfg(unix)]
    assert!(said.contains("(system error "), "{said}");
    assert!(!said.contains("(system error 0)"), "{said}");
}

/// A failed open leaves no connection to ask for SQLite's number, so what it says is told apart.
#[test]
fn an_open_sqlite_refuses_says_the_threads_last_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("swapped.db");
    drop(db::open(&path, STEPS, Durability::Normal).unwrap());
    let scrubbed = path.clone();
    // A folder takes the file's name after the look at it: there, and not SQLite's to open.
    let said = at_the_gate(
        move || match db::open_plain_for_scrub(&scrubbed) {
            Ok(_) => panic!("a folder opened"),
            Err(e) => format!("{e:#}"),
        },
        || {
            db::clear(&path).unwrap();
            std::fs::create_dir(&path).unwrap();
        },
    );
    let opening = format!("opening {}", path.display());
    assert!(said.starts_with(&opening), "{said}");
    assert!(!said.contains("(system error "), "{said}");
    assert!(!said.contains("(last system error 0)"), "{said}");
    // Windows may have cleared its last error by then, and none is said.
    #[cfg(unix)]
    assert!(
        said.starts_with(&format!("{opening} (last system error ")),
        "{said}"
    );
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
