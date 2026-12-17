//! What a commercial caller's writes are read as. A stamp raises one note, or one path that has no
//! note yet, to the tier of the caller that wrote it. The store keeps it, never the file, so editing
//! the note changes nothing; a reader meets it through `visible_notes` (`caller_view`). A write
//! through brain's own tools records the stamp before the file is made, keyed by its path; the
//! pass that gives the file an identity copies the stamp to it, so a rename keeps it, and keeps
//! one on the path the note is at, so a note that loses its identity there does not lose it.

use std::io::ErrorKind;
use std::path::Path;

use brain_note::floor::Tier;
use brain_platform::fs::{Privacy, remove, write_atomic};
use rusqlite::{OptionalExtension, params};
use sha2::{Digest, Sha256};

use crate::Index;
use crate::store::Store;

/// Where the saves brain could not stamp wait for a pass, under its data folder.
const OWED: &str = "stamps-owed";

/// Keeps that the tool behind `caller` saved the file at `path`, a path in the vault, when the
/// store could not be asked or written: the next pass stamps it.
pub fn owe(data: &Path, caller: &str, path: &str) -> anyhow::Result<()> {
    let name: String = Sha256::digest(format!("{caller}\n{path}"))
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let text = format!("{caller}\n{path}");
    write_atomic(
        data,
        &Path::new(OWED).join(name),
        text.as_bytes(),
        Privacy::Private,
    )?;
    Ok(())
}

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

/// What an insert of a stamp does where one is there already: the higher tier stays, ranked as
/// `Tier` orders them.
pub(crate) fn keep_higher() -> String {
    let rank = |column: &str| {
        let arms: String = Tier::ALL
            .iter()
            .map(|t| format!(" WHEN '{}' THEN {}", t.as_str(), *t as u8))
            .collect();
        format!("CASE {column}{arms} END")
    };
    format!(
        "ON CONFLICT(key) DO UPDATE SET tier = excluded.tier WHERE {} > {}",
        rank("excluded.tier"),
        rank("tier")
    )
}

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
                "INSERT INTO stamps(key, kind, tier) VALUES (?1, ?2, ?3) {}",
                keep_higher()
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

impl Index {
    /// Stamps each save that waits for it, at the tier the store gives its caller now.
    pub(crate) fn settle_owed(&self) -> anyhow::Result<()> {
        let entries = match std::fs::read_dir(self.data.join(OWED)) {
            Ok(entries) => entries,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        for entry in entries {
            let entry = entry?;
            // A dot file is a write still under way.
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            // One that cannot be read now, or that another pass just took, is left to the next.
            let Ok(owed) = std::fs::read_to_string(entry.path()) else {
                continue;
            };
            if let Some((caller, path)) = owed.split_once('\n') {
                self.conn.execute(
                    &format!(
                        "INSERT INTO store.stamps(key, kind, tier)
                         SELECT ?2, 'path', tier FROM store.callers
                         WHERE id = ?1 AND tier <> 'consumer' {}",
                        keep_higher()
                    ),
                    params![caller, path],
                )?;
            }
            remove(&entry.path())?;
        }
        Ok(())
    }
}
