//! brain's own store: vaults, sources, a record per note, what the person told brain about it,
//! and its history. It is never rebuilt, so it syncs every commit and is copied before a migration.

use std::fmt;
use std::path::Path;

use brain_platform::fs::FileId;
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
