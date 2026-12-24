//! Daily numbered copies (`<number>.<day>.db`), unreadable-file archival, and whole-copy restore
//! shared by brain's durable record files.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use anyhow::Context;
use brain_platform::fs::{create_dir_private, remove, rename_within, wait_at_gate};
use jiff::Timestamp;
use jiff::civil::Date;
use rusqlite::{Connection, ErrorCode};

use crate::db::{self, Durability};
use crate::files;

const KEPT: usize = 7;

/// Names one durable database file and its daily-copies folder inside brain's data directory.
pub struct Copied<'a> {
    pub file: &'a str,
    pub dir: &'a str,
    pub label: &'a str,
}

/// Where a lost database came back from.
#[derive(Debug, PartialEq, Eq)]
pub enum Restored {
    FromCopy(Date),
    /// No copy could be read.
    Fresh,
}

/// A daily copy, named `<number>.<day>.db`.
pub(crate) struct Daily {
    number: u64,
    day: Date,
    pub(crate) path: PathBuf,
}

/// Whether `dir` holds at least one entry.
pub fn has_any(dir: &Path) -> bool {
    fs::read_dir(dir).is_ok_and(|mut d| d.next().is_some())
}

/// Makes a copy of `open()` in `spec.dir`, numbered one above the highest there, unless that one
/// is dated `today`; then removes all but the `KEPT` highest numbered, and any a cut run left half
/// made. `true` when it made one. The number orders them, so a clock set wrong deletes none.
pub fn copy_today(
    data: &Path,
    spec: &Copied<'_>,
    today: Date,
    open: impl FnOnce() -> anyhow::Result<Connection>,
) -> anyhow::Result<bool> {
    let dir = data.join(spec.dir);
    create_dir_private(&dir)?;
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().contains(".tmp.") {
            remove(&entry.path())?;
        }
    }
    let newest = list(&dir)?.into_iter().next();
    let made = !newest.as_ref().is_some_and(|c| c.day == today);
    if made {
        let number = newest.map_or(1, |c| c.number + 1);
        let to = dir.join(format!("{number}.{today}.db"));
        let conn = open()?;
        db::vacuum_into(&conn, &to)
            .with_context(|| format!("copying brain's record of your {}", spec.label))?;
    }
    for old in list(&dir)?.into_iter().skip(KEPT) {
        remove(&old.path)?;
    }
    wait_at_gate(GATE);
    Ok(made)
}

/// A test acts here, with today's copy in place and the oldest gone, before the caller lets go of
/// what its `open` held.
const GATE: &str = "BRAIN_TEST_COPY_GATE";

/// The copies in `dir`, the highest number first; none when there is no such folder.
pub(crate) fn list(dir: &Path) -> anyhow::Result<Vec<Daily>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut found: Vec<Daily> = entries
        .filter_map(|e| {
            let path = e.ok()?.path();
            let (number, day) = path
                .file_name()?
                .to_str()?
                .strip_suffix(".db")?
                .split_once('.')?;
            let (number, day) = (number.parse().ok()?, day.parse().ok()?);
            Some(Daily { number, day, path })
        })
        .collect();
    found.sort_by_key(|c| std::cmp::Reverse(c.number));
    Ok(found)
}

fn aside_prefix(file: &str) -> String {
    format!("{file}{}", files::UNREADABLE)
}

/// Renames a database SQLite cannot read whole, with its logs, to a name of its own,
/// so a copy can take its place and nothing of it is lost.
pub fn move_unreadable_aside(data: &Path, file: &str, now: Timestamp) -> anyhow::Result<()> {
    if unreadable(&data.join(file)) {
        move_aside_existing(data, file, now)?;
    }
    Ok(())
}

/// Renames `file` in `data`, with its `-wal`, `-shm` and `-journal`, to a set-aside name of its
/// own, whatever it holds. Where it went, or `None` when none of them was there.
pub fn move_aside_existing(
    data: &Path,
    file: &str,
    now: Timestamp,
) -> anyhow::Result<Option<PathBuf>> {
    // The logs go first: a log left beside a missing database is deleted when another takes its place.
    const ENDS: [&str; 4] = ["-wal", "-shm", "-journal", ""];
    let prefix = aside_prefix(file);
    let mut second = now.as_second();
    let name = loop {
        let name = format!("{prefix}{second}");
        let taken = ENDS
            .iter()
            .any(|end| fs::symlink_metadata(data.join(format!("{name}{end}"))).is_ok());
        if !taken {
            break name;
        }
        second += 1;
    };
    let mut moved = false;
    for end in ENDS {
        let from = format!("{file}{end}");
        let to = format!("{name}{end}");
        match rename_within(data, Path::new(&from), Path::new(&to)) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            renamed => {
                renamed.with_context(|| format!("setting {from} aside"))?;
                moved = true;
            }
        }
    }
    Ok(moved.then(|| data.join(name)))
}

/// Whether SQLite says the file at `path` is not a database it can read whole. Any other failure
/// says nothing of what it holds, and is left to the open that follows.
pub(crate) fn unreadable(path: &Path) -> bool {
    match db::quick_check(path) {
        Ok(said) => said != "ok",
        Err(e) => matches!(
            e.sqlite_error_code(),
            Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)
        ),
    }
}

/// The unreadable databases for `file` set aside in `data`, by name.
pub fn set_aside(data: &Path, file: &str) -> Vec<String> {
    let prefix = aside_prefix(file);
    let mut names: Vec<String> = fs::read_dir(data)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|name| {
            name.strip_prefix(&prefix)
                .is_some_and(|second| second.bytes().all(|b| b.is_ascii_digit()))
        })
        .collect();
    names.sort();
    names
}

/// Whether anything of `file` is set aside in `data`, a log that had no file to go with included.
pub fn left_aside(data: &Path, file: &str) -> io::Result<bool> {
    let prefix = aside_prefix(file);
    for entry in fs::read_dir(data)? {
        if entry?.file_name().to_string_lossy().starts_with(&prefix) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Puts the highest numbered copy in `spec.dir` that reads whole in place of `spec.file`, migrated
/// to each of `migrations` in turn beside the target and never inside `spec.dir`, running
/// `after_migrate` before sealing. Each open is closed before the next, since Windows cannot
/// replace a file still open.
pub fn restore(
    data: &Path,
    spec: &Copied<'_>,
    migrations: &[&db::Migrations],
    after_migrate: impl FnOnce(&Connection, Date) -> anyhow::Result<()>,
) -> anyhow::Result<Restored> {
    let (last, first) = migrations
        .split_last()
        .context("a restore names the migrations of its file")?;
    let built = data.join(files::building(spec.file));
    for copy in list(&data.join(spec.dir))? {
        let Some(conn) = whole(&copy.path) else {
            continue;
        };
        db::clear(&built)?;
        db::vacuum_into(&conn, &built)?;
        drop(conn);
        for migrations in first {
            drop(db::open(&built, migrations, Durability::Full)?);
        }
        let conn = db::open(&built, last, Durability::Full)?;
        after_migrate(&conn, copy.day)?;
        db::seal(conn, &built, &data.join(spec.file))?;
        let migrated = format!("{}.v", files::building(spec.file));
        for entry in fs::read_dir(data)? {
            let entry = entry?;
            if entry.file_name().to_string_lossy().starts_with(&migrated) {
                remove(&entry.path())?;
            }
        }
        return Ok(Restored::FromCopy(copy.day));
    }
    Ok(Restored::Fresh)
}

/// A copy opened to read, when SQLite finds it whole. One cut to nothing is not: SQLite reads an
/// empty file as a whole database with no tables.
pub(crate) fn whole(path: &Path) -> Option<Connection> {
    if empty(path) {
        return None;
    }
    let conn = db::open_read_only(path).ok()??;
    let check: String = conn
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .ok()?;
    (check == "ok").then_some(conn)
}

/// Whether `path` is a file with nothing in it, as a write cut short can leave a copy.
pub(crate) fn empty(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() == 0)
}
