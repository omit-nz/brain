//! `sync.db`: what team sync cannot read again from anywhere else, in its own file so a release
//! before this one keeps working on the same data folder. Never rebuilt: a log's high-water mark
//! and applied cursor, the control entries, which folder a log is, a row for each synced file with
//! its merge base, and the person's yes, the wipe and the refusals that must outlive a restart.

#![allow(unused)]

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use brain_index::db::{self, Durability, Migrations};
use brain_wire::{Entry, Head, Id, Wire};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

pub const MIGRATIONS: &Migrations = &Migrations {
    namespace: "sync",
    steps: &[("0001_sync", include_str!("../migrations/0001_sync.sql"))],
};

/// How many times in a row a log may get the same refusal before it stops.
pub const STOP_AFTER: u32 = 5;

const OFF: &str = "off";

pub struct State {
    conn: Connection,
}

pub(crate) fn int(n: u64) -> Result<i64> {
    i64::try_from(n).context("a number past what sync.db holds")
}

pub(crate) fn count(n: i64) -> Result<u64> {
    u64::try_from(n).context("sync.db holds a negative number")
}

pub(crate) fn hash(bytes: Vec<u8>) -> Result<[u8; 32]> {
    bytes
        .try_into()
        .map_err(|_| anyhow::anyhow!("sync.db holds a hash that is not 32 bytes"))
}

pub(crate) fn id(text: &str) -> Result<Id> {
    Id::parse(text).map_err(|_| anyhow::anyhow!("sync.db holds an id that is not 32 hex"))
}

fn text(path: &Path) -> Result<&str> {
    path.to_str().context("a path that is not UTF-8")
}

impl State {
    /// Opens `sync.db` at `path`, making it, owner-only and synced on every commit.
    pub fn open(path: &Path) -> Result<State> {
        let _ = (path);
        todo!("Task 7")
    }

    /// A write that is all of its statements or none.
    fn write<T>(&self, body: impl FnOnce(&Transaction<'_>) -> Result<T>) -> Result<T> {
        let _ = (body);
        todo!("Task 7")
    }

    /// The highest head seen of `log`.
    pub fn high_water(&self, log: Id) -> Result<Option<Head>> {
        let _ = (log);
        todo!("Task 7")
    }

    /// Raises the high-water mark to `head`; a head no higher is not recorded. Whether a head is a
    /// fork is for the caller to judge before it asks.
    pub fn raise_high_water(&self, log: Id, head: Head) -> Result<()> {
        let _ = (log, head);
        todo!("Task 7")
    }

    /// The sequence of `log` applied to disk, 0 before any.
    pub fn cursor(&self, log: Id) -> Result<u64> {
        let _ = (log);
        todo!("Task 7")
    }

    /// Moves the applied cursor forward to `seq`; it never goes back.
    pub fn set_cursor(&self, log: Id, seq: u64) -> Result<()> {
        let _ = (log, seq);
        todo!("Task 7")
    }

    /// Keeps a control entry of a log. One already held at its sequence stays as it was.
    pub fn put_control(&self, entry: &Entry) -> Result<()> {
        let _ = (entry);
        todo!("Task 7")
    }

    /// The control entries held of `log`, in log order.
    pub fn control(&self, log: Id) -> Result<Vec<Entry>> {
        let _ = (log);
        todo!("Task 7")
    }

    /// Maps `log` to the folder it is on this computer, replacing the folder it had.
    pub fn set_folder(&self, log: Id, path: &Path) -> Result<()> {
        let _ = (log, path);
        todo!("Task 7")
    }

    pub fn folder(&self, log: Id) -> Result<Option<PathBuf>> {
        let _ = (log);
        todo!("Task 7")
    }

    pub fn folders(&self) -> Result<Vec<(Id, PathBuf)>> {
        todo!("Task 7")
    }

    pub fn forget_folder(&self, log: Id) -> Result<()> {
        let _ = (log);
        todo!("Task 7")
    }

    /// Folds the write-ahead log into the file and empties it, so a cleared merge base or a
    /// dropped row leaves it too.
    pub fn forget_wal(&self) -> Result<()> {
        todo!("Task 7")
    }

    pub fn set_off(&self, off: bool) -> Result<()> {
        let _ = (off);
        todo!("Task 7")
    }

    pub fn is_off(&self) -> Result<bool> {
        todo!("Task 7")
    }

    /// Counts a refusal of `status` for `log`: the same one again adds to the count and another
    /// starts it at 1. The log stops at `STOP_AFTER`. Returns the count.
    pub fn record_refusal(&self, log: Id, status: u16) -> Result<u32> {
        let _ = (log, status);
        todo!("Task 7")
    }

    /// A good answer: the count starts again. A log that has stopped stays stopped until `restart`.
    pub fn clear_refusals(&self, log: Id) -> Result<()> {
        let _ = (log);
        todo!("Task 7")
    }

    /// How many refusals stopped `log`, if it has stopped.
    pub fn stopped(&self, log: Id) -> Result<Option<u32>> {
        let _ = (log);
        todo!("Task 7")
    }

    /// Starts a stopped log again (`reset`).
    pub fn restart(&self, log: Id) -> Result<()> {
        let _ = (log);
        todo!("Task 7")
    }
}

fn set_cursor(tx: &Transaction<'_>, log: Id, seq: u64) -> Result<()> {
    tx.execute(
        "INSERT INTO logs(log, cursor) VALUES (?1, ?2)
         ON CONFLICT(log) DO UPDATE SET cursor = max(cursor, excluded.cursor)",
        params![log.hex(), int(seq)?],
    )?;
    Ok(())
}
