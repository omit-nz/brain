//! The rows of synced files, and the marks of what brain's own hook or capture wrote.

use anyhow::{Result, bail, ensure};
use brain_wire::Id;
use rusqlite::{OptionalExtension, Transaction, params};

use super::{State, count, hash, id, int, set_cursor};

/// Whose text a file holds: found or written here, received by sync, or received and then edited
/// here. Only a `Received` file is ever deleted by a wipe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Local,
    Received,
    /// Received, then changed on this computer and sent from here.
    Edited,
}

impl Origin {
    fn name(self) -> &'static str {
        match self {
            Origin::Local => "Local",
            Origin::Received => "Received",
            Origin::Edited => "Edited",
        }
    }

    fn parse(name: &str) -> Result<Origin> {
        match name {
            "Local" => Ok(Origin::Local),
            "Received" => Ok(Origin::Received),
            "Edited" => Ok(Origin::Edited),
            other => bail!("sync.db holds an origin {other:?}"),
        }
    }
}

/// A file row as `intend` records it: not yet written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Intent {
    pub file: Id,
    pub path: String,
    /// The log sequence of the entry this version came from.
    pub version: u64,
    /// What is being written.
    pub body_hash: [u8; 32],
    /// What the file held when the intent was recorded, none when there was no file.
    pub replaces_hash: Option<[u8; 32]>,
    /// The plaintext merge base.
    pub body: Option<Vec<u8>>,
    pub origin: Origin,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRow {
    pub log: Id,
    pub file: Id,
    pub path: String,
    pub version: u64,
    pub body_hash: [u8; 32],
    pub replaces_hash: Option<[u8; 32]>,
    pub body: Option<Vec<u8>>,
    pub origin: Origin,
    /// False from the intent until the file is on disk.
    pub written: bool,
}

impl State {
    /// Records every row, unwritten, in one transaction. What is held of a file decides what an
    /// intent does to it:
    ///
    /// - Unwritten: merged. The row takes the new intent and stays unwritten. Refusing it would
    ///   leave the row of a crashed pass holding the cursor for good. `replaces_hash` is taken too,
    ///   so it must be what the caller has just read on disk: the crashed write may have landed.
    /// - Written, and the intent is of a later version: the file is about to be written again.
    /// - Written, and the intent is of the same version, path and text: it has landed, and the row
    ///   stays as it is.
    /// - Written, and the intent is of an older version, or of another path or text at the same
    ///   one: refused, and none of the batch is recorded.
    pub fn intend(&self, log: Id, rows: &[Intent]) -> Result<()> {
        self.write(|tx| put_rows(tx, log, rows))
    }

    /// Marks a file's row unwritten before the file is moved away, so that a death in between
    /// sends nothing of it. A written row's file holds its text, and that becomes what it held; a
    /// row already unwritten keeps what it says the file held.
    pub fn unsettle(&self, log: Id, file: Id) -> Result<()> {
        let marked = self.conn.execute(
            "UPDATE files SET written = 0,
                 replaces_hash = CASE written WHEN 1 THEN body_hash ELSE replaces_hash END
             WHERE log = ?1 AND file = ?2",
            [log.hex(), file.hex()],
        )?;
        ensure!(marked == 1, "no row for file {} to unsettle", file.hex());
        Ok(())
    }

    /// Marks the rows of `files` written in one transaction, and moves the applied cursor to
    /// `cursor` when given: the caller gives none when a file was refused. A file with no row marks
    /// none of them, and the cursor does not pass a row still unwritten. A cursor above the high
    /// water refuses the whole call and rolls back the file marks of that call, so the pull that
    /// read the entries raises the high water before `apply` calls this. A pass of control entries
    /// alone has no file to mark: it moves the cursor with `written(log, &[], Some(seq))`.
    pub fn written(&self, log: Id, files: &[Id], cursor: Option<u64>) -> Result<()> {
        self.written_with(log, &[], files, cursor)
    }

    /// `written`, with `rows` recorded again in the same transaction, so that no death leaves one
    /// of them rewritten and not marked.
    pub(crate) fn written_with(
        &self,
        log: Id,
        rows: &[Intent],
        files: &[Id],
        cursor: Option<u64>,
    ) -> Result<()> {
        self.write(|tx| {
            put_rows(tx, log, rows)?;
            let mut mark =
                tx.prepare("UPDATE files SET written = 1 WHERE log = ?1 AND file = ?2")?;
            for file in files {
                let marked = mark.execute(params![log.hex(), file.hex()])?;
                ensure!(
                    marked == 1,
                    "no row for file {} to mark written",
                    file.hex()
                );
            }
            if let Some(seq) = cursor {
                set_cursor(tx, log, seq)?;
            }
            Ok(())
        })
    }

    pub fn file(&self, log: Id, file: Id) -> Result<Option<FileRow>> {
        let mut stmt = self
            .conn
            .prepare(&format!("{SELECT_FILE} WHERE log = ?1 AND file = ?2"))?;
        stmt.query_row([log.hex(), file.hex()], row)
            .optional()?
            .map(FileRow::try_from)
            .transpose()
    }

    /// Every row of `log`, in file order.
    pub fn files(&self, log: Id) -> Result<Vec<FileRow>> {
        let mut stmt = self
            .conn
            .prepare(&format!("{SELECT_FILE} WHERE log = ?1 ORDER BY file"))?;
        let rows = stmt.query_map([log.hex()], row)?;
        rows.map(|r| FileRow::try_from(r?)).collect()
    }

    /// Makes a `Received` row `Edited` in one statement, leaving whether it is written as it was.
    pub(crate) fn mark_edited(&self, log: Id, file: Id) -> Result<()> {
        self.conn.execute(
            "UPDATE files SET origin = ?3 WHERE log = ?1 AND file = ?2 AND origin = ?4",
            [
                log.hex().as_str(),
                file.hex().as_str(),
                Origin::Edited.name(),
                Origin::Received.name(),
            ],
        )?;
        Ok(())
    }

    /// Drops a file's row, merge base and all.
    pub fn forget_file(&self, log: Id, file: Id) -> Result<()> {
        self.conn.execute(
            "DELETE FROM files WHERE log = ?1 AND file = ?2",
            [log.hex(), file.hex()],
        )?;
        Ok(())
    }

    /// Clears a file's plaintext merge base and keeps the row.
    pub fn clear_merge_base(&self, log: Id, file: Id) -> Result<()> {
        self.conn.execute(
            "UPDATE files SET body = NULL WHERE log = ?1 AND file = ?2",
            [log.hex(), file.hex()],
        )?;
        Ok(())
    }

    /// Notes that brain's own hook or capture wrote `path` with this hash. A path has one mark:
    /// a later write replaces it.
    pub fn record_agent_write(&self, path: &str, hash: [u8; 32]) -> Result<()> {
        self.conn.execute(
            "INSERT INTO agent_writes(path, hash) VALUES (?1, ?2)
             ON CONFLICT(path) DO UPDATE SET hash = excluded.hash",
            params![path, hash],
        )?;
        Ok(())
    }

    pub fn is_agent_write(&self, path: &str, hash: [u8; 32]) -> Result<bool> {
        Ok(self
            .conn
            .query_row(
                "SELECT 1 FROM agent_writes WHERE path = ?1 AND hash = ?2",
                params![path, hash],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// Drops the mark of `path` for the version the pass that labelled the file pushed, once it
    /// has: a later write of the path has its own mark, and keeps it.
    pub fn forget_agent_write(&self, path: &str, hash: [u8; 32]) -> Result<()> {
        self.conn.execute(
            "DELETE FROM agent_writes WHERE path = ?1 AND hash = ?2",
            params![path, hash],
        )?;
        Ok(())
    }
}

/// Records `rows` as not yet written, by the rule `State::intend` gives.
fn put_rows(tx: &Transaction<'_>, log: Id, rows: &[Intent]) -> Result<()> {
    let mut put = tx.prepare(
        "INSERT INTO files
         (log, file, path, version, body_hash, replaces_hash, body, origin, written)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0)
         ON CONFLICT(log, file) DO UPDATE SET
             path = excluded.path, version = excluded.version,
             body_hash = excluded.body_hash, replaces_hash = excluded.replaces_hash,
             body = excluded.body, origin = excluded.origin, written = 0
         WHERE written = 0 OR excluded.version > version",
    )?;
    let mut landed = tx.prepare(
        "SELECT 1 FROM files WHERE log = ?1 AND file = ?2 AND written = 1
         AND version = ?3 AND path = ?4 AND body_hash = ?5",
    )?;
    for row in rows {
        let recorded = put.execute(params![
            log.hex(),
            row.file.hex(),
            row.path,
            int(row.version)?,
            row.body_hash,
            row.replaces_hash,
            row.body,
            row.origin.name(),
        ])?;
        ensure!(
            recorded == 1
                || landed.exists(params![
                    log.hex(),
                    row.file.hex(),
                    int(row.version)?,
                    row.path,
                    row.body_hash,
                ])?,
            "file {} is written at this version or a later one",
            row.file.hex()
        );
    }
    Ok(())
}

const SELECT_FILE: &str =
    "SELECT log, file, path, version, body_hash, replaces_hash, body, origin, written FROM files";

type Raw = (
    String,
    String,
    String,
    i64,
    Vec<u8>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    String,
    bool,
);

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Raw> {
    Ok((
        r.get(0)?,
        r.get(1)?,
        r.get(2)?,
        r.get(3)?,
        r.get(4)?,
        r.get(5)?,
        r.get(6)?,
        r.get(7)?,
        r.get(8)?,
    ))
}

impl TryFrom<Raw> for FileRow {
    type Error = anyhow::Error;

    fn try_from(raw: Raw) -> Result<FileRow> {
        let (log, file, path, version, body_hash, replaces_hash, body, origin, written) = raw;
        Ok(FileRow {
            log: id(&log)?,
            file: id(&file)?,
            path,
            version: count(version)?,
            body_hash: hash(body_hash)?,
            replaces_hash: replaces_hash.map(hash).transpose()?,
            body,
            origin: Origin::parse(&origin)?,
            written,
        })
    }
}
