//! brain's own store: vaults, sources, a record per note, what the person told brain about it,
//! and its history. It is never rebuilt, so it syncs every commit and is copied before a migration.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Context;
use brain_platform::fs::{FileId, create_dir_private, remove};
use jiff::Span;
use jiff::civil::Date;
use rusqlite::Connection;
use uuid::Uuid;

use crate::db::{self, Durability};
use crate::files;

pub const MIGRATIONS: &[&str] = &[include_str!("../migrations/store/0001_store.sql")];

/// The store does not exist yet: brain is still making it.
#[derive(Debug)]
pub struct Updating;

impl fmt::Display for Updating {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("brain is updating its record of your notes")
    }
}

impl std::error::Error for Updating {}

pub struct Store {
    conn: Connection,
}

impl Store {
    /// Opens the store in `data`. Only the upgrade and setup make one, so a missing store is
    /// `Updating`, and nothing is made.
    pub fn open(data: &Path) -> anyhow::Result<Store> {
        let conn = db::open_existing(&data.join(files::STORE), MIGRATIONS, Durability::Full)?
            .ok_or(Updating)?;
        Ok(Store { conn })
    }

    /// Records that the traces of these notes were purged, so no later pass asks again.
    pub fn mark_purged(&self, ids: &[Uuid]) -> anyhow::Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        for id in ids {
            tx.execute(
                "UPDATE notes SET purge_owed_at = NULL WHERE id = ?1",
                [id.to_string()],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}

/// Makes today's copy of the store in `store-copies/` unless it is there, and removes the copies
/// more than seven days older and any a cut run left half made. `true` when it made one.
pub fn copy_today(data: &Path, today: Date) -> anyhow::Result<bool> {
    let dir = data.join(files::COPIES);
    create_dir_private(&dir)?;
    let oldest = today.checked_sub(Span::new().days(7))?;
    for entry in fs::read_dir(&dir)? {
        let path = entry?.path();
        let stale = match day_of(&path) {
            Some(day) => day < oldest,
            None => path.to_string_lossy().contains(".tmp."),
        };
        if stale {
            remove(&path)?;
        }
    }
    let to = dir.join(format!("{today}.db"));
    if to.exists() {
        return Ok(false);
    }
    db::vacuum_into(&Store::open(data)?.conn, &to)
        .context("copying brain's record of your notes")?;
    Ok(true)
}

/// The day a copy was made, from its name.
fn day_of(path: &Path) -> Option<Date> {
    path.file_name()?
        .to_str()?
        .strip_suffix(".db")?
        .parse()
        .ok()
}

/// Where a lost store came back from.
#[derive(Debug)]
pub enum Restored {
    FromCopy(Date),
    /// No copy could be read.
    Fresh,
}

/// Puts the newest copy that reads whole in place of a lost store, migrated to this release's
/// schema beside the store and never in `store-copies/`, and with no shared folder (spec: "never
/// restored from a copy"). The index is kept: a pass drops every row whose record the copy lacks.
pub fn restore(data: &Path) -> anyhow::Result<Restored> {
    let mut copies: Vec<(Date, PathBuf)> = match fs::read_dir(data.join(files::COPIES)) {
        Ok(entries) => entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter_map(|path| Some((day_of(&path)?, path)))
            .collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e.into()),
    };
    copies.sort_by_key(|c| std::cmp::Reverse(c.0));
    let built = data.join(format!("{}.building", files::STORE));
    for (day, copy) in copies {
        let Some(conn) = whole(&copy) else {
            continue;
        };
        for end in ["", "-wal", "-shm"] {
            remove(Path::new(&format!("{}{end}", built.display())))?;
        }
        db::vacuum_into(&conn, &built)?;
        drop(conn);
        let conn = db::open(&built, MIGRATIONS, Durability::Full)?;
        conn.execute("UPDATE vaults SET shared_folder = NULL", [])?;
        db::seal(conn, &built, &data.join(files::STORE))?;
        let migrated = format!("{}.building.v", files::STORE);
        for entry in fs::read_dir(data)? {
            let entry = entry?;
            if entry.file_name().to_string_lossy().starts_with(&migrated) {
                remove(&entry.path())?;
            }
        }
        return Ok(Restored::FromCopy(day));
    }
    Ok(Restored::Fresh)
}

/// A copy opened to read, when SQLite finds it whole.
fn whole(path: &Path) -> Option<Connection> {
    let conn = db::open_read_only(path).ok()??;
    let check: String = conn
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .ok()?;
    (check == "ok").then_some(conn)
}

/// A file identity as the store's `volume`, `file_id` and `birth_ns` columns hold it: all three or
/// none. SQLite holds no unsigned or 128-bit integer, so the volume is its bits as an `i64`, the
/// file id 16 big-endian bytes, and a birth time beyond an `i64` of nanoseconds stores nothing.
pub fn file_columns(file: Option<FileId>) -> (Option<i64>, Option<Vec<u8>>, Option<i64>) {
    let Some((f, birth)) = file.and_then(|f| Some((f, i64::try_from(f.birth_ns).ok()?))) else {
        return (None, None, None);
    };
    (
        Some(f.volume as i64),
        Some(f.file.to_be_bytes().to_vec()),
        Some(birth),
    )
}

/// The file identity `file_columns` stored, or none.
pub fn file_from_columns(
    volume: Option<i64>,
    file: Option<Vec<u8>>,
    birth_ns: Option<i64>,
) -> Option<FileId> {
    Some(FileId {
        volume: volume? as u64,
        file: u128::from_be_bytes(file?.try_into().ok()?),
        birth_ns: birth_ns?.into(),
    })
}
