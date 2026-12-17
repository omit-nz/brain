//! What a commercial caller's writes are read as. A stamp raises one note, or one path that has no
//! note yet, to the tier of the caller that wrote it. The store keeps it, never the file, so editing
//! the note changes nothing; a reader meets it through `visible_notes` (`caller_view`). A write
//! through brain's own tools records the stamp before the file is made, keyed by its path; the
//! pass that gives the file an identity copies the stamp to it, so a rename keeps it, and keeps
//! one on the path the note is at, so a note that loses its identity there does not lose it.

use brain_note::floor::Tier;
use rusqlite::OptionalExtension;

use crate::store::Store;

/// What a stamp is keyed by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keyed {
    /// The note's id in the store.
    Note,
    /// A path in the vault, for a file with no identity yet.
    Path,
}

impl Keyed {
    fn as_str(self) -> &'static str {
        match self {
            Keyed::Note => "note",
            Keyed::Path => "path",
        }
    }
}

/// A tier as a number, in SQL: the stamp that is higher is the one that stays.
pub(crate) const RANK: &str =
    "CASE tier WHEN 'consumer' THEN 0 WHEN 'commercial' THEN 1 ELSE 2 END";
pub(crate) const NEW_RANK: &str =
    "CASE excluded.tier WHEN 'consumer' THEN 0 WHEN 'commercial' THEN 1 ELSE 2 END";

impl Store {
    /// Raises the stamp at `key` to at least `tier`, making it when there is none: a stamp is never
    /// lowered. Whether this made the row.
    pub fn stamp(&self, key: &str, kind: Keyed, tier: Tier) -> anyhow::Result<bool> {
        let tx = self.conn.unchecked_transaction()?;
        let made = tx
            .query_row("SELECT 1 FROM stamps WHERE key = ?1", [key], |_| Ok(()))
            .optional()?
            .is_none();
        tx.execute(
            &format!(
                "INSERT INTO stamps(key, kind, tier) VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET tier = excluded.tier
                 WHERE {NEW_RANK} > {RANK}"
            ),
            rusqlite::params![key, kind.as_str(), tier.as_str()],
        )?;
        tx.commit()?;
        Ok(made)
    }

    /// Takes back the stamp at `key`, for a write that made it and never made its file.
    pub fn unstamp(&self, key: &str) -> anyhow::Result<()> {
        self.conn
            .execute("DELETE FROM stamps WHERE key = ?1", [key])?;
        Ok(())
    }
}
