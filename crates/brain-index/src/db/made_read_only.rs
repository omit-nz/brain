//! The door of a reader that may write nothing, and what every writer does so that there can be
//! one: SQLite reads a WAL database in a folder it cannot write only while `-wal` and `-shm` are
//! there, so a writer keeps them at its last close, the log emptied.

use std::ffi::{CString, c_int};
use std::fs::Metadata;
use std::io::ErrorKind;
use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, ffi};

use super::{Applied, Migrations, open_file, opened};

/// Has `conn`'s database `schema` keep `-wal` and `-shm` when `conn` is the last to close it, and
/// empty the log then, or a row deleted before would stay in it.
pub(super) fn keep_log(conn: &Connection, schema: &str) -> rusqlite::Result<()> {
    let name = CString::new(schema)?;
    let mut keep: c_int = 1;
    // SAFETY: the handle is `conn`'s own, open while `conn` is borrowed, `name` outlives the call,
    // and this control reads and writes one `int`.
    let code = unsafe {
        ffi::sqlite3_file_control(
            conn.handle(),
            name.as_ptr(),
            ffi::SQLITE_FCNTL_PERSIST_WAL,
            (&raw mut keep).cast(),
        )
    };
    if code != ffi::SQLITE_OK {
        let error = ffi::Error::new(code);
        return Err(rusqlite::Error::SqliteFailure(error, None));
    }
    conn.pragma_update(Some(schema), "journal_size_limit", 0)
}

/// The metadata of `path`, or None only where nothing is there: a path that cannot be looked at
/// is an error of its own, which starting the daemon would not mend.
fn found(path: &Path) -> std::io::Result<Option<Metadata>> {
    match std::fs::metadata(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        found => found.map(Some),
    }
}

/// `open_made`, for a reader that may write nothing, the data folder's modes included: no store,
/// one without its `-wal` or `-shm`, or one behind `migrations`, is `Updating`, and one from a
/// newer brain is `Newer`.
pub fn open_made_read_only(
    data: &Path,
    file: &str,
    migrations: &Migrations,
    busy: Duration,
) -> anyhow::Result<Connection> {
    let path = data.join(file);
    let made = found(&data.join(crate::files::BRAIN_MADE))?.is_some();
    let there = found(&path)?.is_some_and(|m| m.is_file() && m.len() > 0);
    if !made || !there {
        return Err(crate::store::Updating.into());
    }
    // Looked for before the open: SQLite would make `-shm` in a folder it can write.
    for end in ["-wal", "-shm"] {
        let mut beside = path.clone().into_os_string();
        beside.push(end);
        if found(Path::new(&beside))?.is_none() {
            return Err(crate::store::Updating.into());
        }
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = opened(open_file(&path, flags), &path)?;
    conn.busy_timeout(busy)?;
    if Applied::read_at(&conn, &path, "main", migrations)?.behind() {
        return Err(crate::store::Updating.into());
    }
    Ok(conn)
}

#[cfg(test)]
mod tests {
    use brain_platform::fs::{Privacy, write_atomic};

    use super::super::*;

    fn make_marker(data: &Path) {
        let marker = Path::new(crate::files::BRAIN_MADE);
        write_atomic(data, marker, b"", Privacy::Private).unwrap();
    }

    #[test]
    fn the_read_only_door_wants_a_made_store_and_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join(crate::files::BRAIN_MADE);
        let steps = crate::store::MIGRATIONS;
        let busy = Duration::from_secs(1);
        let door = || open_made_read_only(dir.path(), "t.db", steps, busy);
        let not_made = |what: &str| {
            let error = door().expect_err(what);
            assert!(error.is::<crate::store::Updating>(), "{what}: {error:#}");
        };
        make_marker(dir.path());
        not_made("no store");
        brain_platform::fs::remove(&marker).unwrap();
        drop(open(&dir.path().join("t.db"), steps, Durability::Full).unwrap());
        not_made("no made marker");
        make_marker(dir.path());
        let wrote = door().unwrap().execute_batch("CREATE TABLE zorblat(x)");
        assert!(wrote.is_err());
    }

    /// A store last closed by 0.13 has neither, and SQLite would make `-shm` where it can.
    #[test]
    fn a_store_without_its_log_files_is_updating_and_is_left_so() {
        let dir = tempfile::tempdir().unwrap();
        let steps = crate::store::MIGRATIONS;
        make_marker(dir.path());
        for gone in [&["-wal", "-shm"][..], &["-wal"], &["-shm"]] {
            drop(open(&dir.path().join("t.db"), steps, Durability::Full).unwrap());
            for end in gone {
                brain_platform::fs::remove(&dir.path().join(format!("t.db{end}"))).unwrap();
            }
            let busy = Duration::from_secs(1);
            let error = open_made_read_only(dir.path(), "t.db", steps, busy).expect_err("no log");
            assert!(error.is::<crate::store::Updating>(), "{gone:?}: {error:#}");
            for end in gone {
                assert!(!dir.path().join(format!("t.db{end}")).exists(), "{gone:?}");
            }
        }
    }

    /// "Start the daemon" mends nothing where the store cannot be looked at. No system can look
    /// at a path that holds a NUL.
    #[test]
    fn a_store_that_cannot_be_looked_at_is_not_updating() {
        let dir = tempfile::tempdir().unwrap();
        make_marker(dir.path());
        let busy = Duration::from_secs(1);
        let steps = crate::store::MIGRATIONS;
        let error = open_made_read_only(dir.path(), "t\0.db", steps, busy).expect_err("no path");
        assert!(!error.is::<crate::store::Updating>(), "{error:#}");
    }

    #[test]
    fn every_writable_opener_keeps_the_wal_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.db");
        let steps = crate::store::MIGRATIONS;
        make_marker(dir.path());
        let kept = |by: &str| {
            let size = |end| std::fs::metadata(dir.path().join(format!("t.db{end}")));
            assert!(size("-shm").is_ok(), "{by}");
            assert_eq!(size("-wal").ok().map(|m| m.len()), Some(0), "{by}");
        };
        let write = |conn: &Connection, table: &str| {
            conn.execute_batch(&format!(
                "CREATE TABLE IF NOT EXISTS {table}(x); INSERT INTO {table} VALUES ('zorblat')"
            ))
            .unwrap();
        };
        let full = Durability::Full;
        write(&open(&path, steps, full).unwrap(), "t");
        kept("open");
        write(&open_existing(&path, steps, full).unwrap().unwrap(), "t");
        kept("open_existing");
        let busy = Duration::from_secs(1);
        let made = open_made(dir.path(), "t.db", steps, full, busy);
        write(&made.unwrap(), "t");
        kept("open_made");
        let conn = open_memory().unwrap();
        attach(&conn, &path, "s", steps).unwrap();
        write(&conn, "s.t");
        drop(conn);
        kept("attach");
        write(&open_copy(&path).unwrap(), "t");
        kept("open_copy");
        assert_eq!(quick_check(&path).unwrap(), "ok");
        kept("quick_check");
    }

    /// The scrub's targets are copies and files put away, which the read-only door never opens.
    #[test]
    fn a_scrub_of_a_file_put_away_leaves_no_log_beside_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.db");
        drop(open(&path, crate::store::MIGRATIONS, Durability::Full).unwrap());
        for end in LOGS {
            let _ = brain_platform::fs::remove(&dir.path().join(format!("t.db{end}")));
        }
        let PlainTarget::Open(conn) = open_plain_for_scrub(&path).unwrap() else {
            panic!("a store to scrub");
        };
        conn.execute_batch("CREATE TABLE zorblat(x)").unwrap();
        drop(conn);
        for end in LOGS {
            assert!(!dir.path().join(format!("t.db{end}")).exists(), "{end}");
        }
    }
}
