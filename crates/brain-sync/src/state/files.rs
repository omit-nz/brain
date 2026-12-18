//! The rows of synced files, and the marks of what brain's own hook or capture wrote.

#![allow(unused)]

use anyhow::{Result, bail, ensure};
use brain_wire::Id;
use rusqlite::{OptionalExtension, params};

use super::{State, count, hash, id, int, set_cursor};

/// Whether sync created a file on this disk, or found it there. Only a `Received` file is ever
/// deleted by a wipe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Local,
    Received,
}

impl Origin {
    fn name(self) -> &'static str {
        match self {
            Origin::Local => "Local",
            Origin::Received => "Received",
        }
    }

    fn parse(name: &str) -> Result<Origin> {
        match name {
            "Local" => Ok(Origin::Local),
            "Received" => Ok(Origin::Received),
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
    /// Records every row, unwritten, in one transaction: a row of a file already held replaces it.
    pub fn intend(&self, log: Id, rows: &[Intent]) -> Result<()> {
        let _ = (log, rows);
        todo!("Task 8")
    }

    /// Marks the rows of `files` written in one transaction, and moves the applied cursor to
    /// `cursor` when given: the caller gives none when a file was refused. A file with no row marks
    /// none of them.
    pub fn written(&self, log: Id, files: &[Id], cursor: Option<u64>) -> Result<()> {
        let _ = (log, files, cursor);
        todo!("Task 8")
    }

    pub fn file(&self, log: Id, file: Id) -> Result<Option<FileRow>> {
        let _ = (log, file);
        todo!("Task 8")
    }

    /// Every row of `log`, in file order.
    pub fn files(&self, log: Id) -> Result<Vec<FileRow>> {
        let _ = (log);
        todo!("Task 8")
    }

    /// Drops a file's row, merge base and all.
    pub fn forget_file(&self, log: Id, file: Id) -> Result<()> {
        let _ = (log, file);
        todo!("Task 8")
    }

    /// Clears a file's plaintext merge base and keeps the row.
    pub fn clear_merge_base(&self, log: Id, file: Id) -> Result<()> {
        let _ = (log, file);
        todo!("Task 8")
    }

    /// Notes that brain's own hook or capture wrote `path` with this hash. A path has one mark:
    /// a later write replaces it.
    pub fn record_agent_write(&self, path: &str, hash: [u8; 32]) -> Result<()> {
        let _ = (path, hash);
        todo!("Task 8")
    }

    pub fn is_agent_write(&self, path: &str, hash: [u8; 32]) -> Result<bool> {
        let _ = (path, hash);
        todo!("Task 8")
    }

    /// Drops the mark of `path`, once the pass that labelled the file has pushed it.
    pub fn forget_agent_write(&self, path: &str) -> Result<()> {
        let _ = (path);
        todo!("Task 8")
    }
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
