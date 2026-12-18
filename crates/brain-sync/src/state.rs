//! `sync.db`: what team sync cannot read again from anywhere else, in its own file so a release
//! before this one keeps working on the same data folder. Never rebuilt: a log's high-water mark
//! and applied cursor, the control entries, which folder a log is, a row for each synced file with
//! its merge base, and the person's yes, the wipe and the refusals that must outlive a restart.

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

mod files;
mod wipe;

pub use files::{FileRow, Intent, Origin};
pub use wipe::WipeRecord;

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
        let conn = db::open(path, MIGRATIONS, Durability::Full)?;
        Ok(State { conn })
    }

    /// A write that is all of its statements or none.
    fn write<T>(&self, body: impl FnOnce(&Transaction<'_>) -> Result<T>) -> Result<T> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let out = body(&tx)?;
        tx.commit()?;
        Ok(out)
    }

    /// The highest head seen of `log`.
    pub fn high_water(&self, log: Id) -> Result<Option<Head>> {
        let row: Option<(Option<i64>, Option<Vec<u8>>)> = self
            .conn
            .query_row(
                "SELECT high_seq, high_hash FROM logs WHERE log = ?1",
                [log.hex()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        match row {
            Some((Some(seq), Some(bytes))) => Ok(Some(Head {
                seq: count(seq)?,
                hash: hash(bytes)?,
            })),
            _ => Ok(None),
        }
    }

    /// Raises the high-water mark to `head`; a head no higher is not recorded. Whether a head is a
    /// fork is for the caller to judge before it asks.
    pub fn raise_high_water(&self, log: Id, head: Head) -> Result<()> {
        self.conn.execute(
            "INSERT INTO logs(log, high_seq, high_hash) VALUES (?1, ?2, ?3)
             ON CONFLICT(log) DO UPDATE SET high_seq = excluded.high_seq, high_hash = excluded.high_hash
             WHERE high_seq IS NULL OR excluded.high_seq > high_seq",
            params![log.hex(), int(head.seq)?, head.hash],
        )?;
        Ok(())
    }

    /// The sequence of `log` applied to disk, 0 before any.
    pub fn cursor(&self, log: Id) -> Result<u64> {
        let seq: Option<i64> = self
            .conn
            .query_row("SELECT cursor FROM logs WHERE log = ?1", [log.hex()], |r| {
                r.get(0)
            })
            .optional()?;
        seq.map_or(Ok(0), count)
    }

    /// Moves the applied cursor forward to `seq`; it never goes back.
    pub fn set_cursor(&self, log: Id, seq: u64) -> Result<()> {
        self.write(|tx| set_cursor(tx, log, seq))
    }

    /// Keeps a control entry of a log. One already held at its sequence stays as it was.
    pub fn put_control(&self, entry: &Entry) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO control(log, seq, entry) VALUES (?1, ?2, ?3)",
            params![entry.log.hex(), int(entry.seq)?, entry.to_bytes()],
        )?;
        Ok(())
    }

    /// The control entries held of `log`, in log order.
    pub fn control(&self, log: Id) -> Result<Vec<Entry>> {
        let mut stmt = self
            .conn
            .prepare("SELECT entry FROM control WHERE log = ?1 ORDER BY seq")?;
        let rows = stmt.query_map([log.hex()], |r| r.get::<_, Vec<u8>>(0))?;
        rows.map(|bytes| {
            Entry::from_bytes(&bytes?).map_err(|_| anyhow::anyhow!("sync.db holds a bad entry"))
        })
        .collect()
    }

    /// Maps `log` to the folder it is on this computer, replacing the folder it had.
    pub fn set_folder(&self, log: Id, path: &Path) -> Result<()> {
        self.conn.execute(
            "INSERT INTO folders(log, path) VALUES (?1, ?2)
             ON CONFLICT(log) DO UPDATE SET path = excluded.path",
            params![log.hex(), text(path)?],
        )?;
        Ok(())
    }

    pub fn folder(&self, log: Id) -> Result<Option<PathBuf>> {
        let path: Option<String> = self
            .conn
            .query_row(
                "SELECT path FROM folders WHERE log = ?1",
                [log.hex()],
                |r| r.get(0),
            )
            .optional()?;
        Ok(path.map(PathBuf::from))
    }

    pub fn folders(&self) -> Result<Vec<(Id, PathBuf)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT log, path FROM folders ORDER BY log")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        rows.map(|row| {
            let (log, path) = row?;
            Ok((id(&log)?, PathBuf::from(path)))
        })
        .collect()
    }

    pub fn forget_folder(&self, log: Id) -> Result<()> {
        self.conn
            .execute("DELETE FROM folders WHERE log = ?1", [log.hex()])?;
        Ok(())
    }

    /// Folds the write-ahead log into the file and empties it, so a cleared merge base or a
    /// dropped row leaves it too.
    pub fn forget_wal(&self) -> Result<()> {
        self.conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
                r.get::<_, i64>(0)
            })
            .context("emptying the write-ahead log")?;
        Ok(())
    }

    pub fn set_off(&self, off: bool) -> Result<()> {
        self.conn.execute(
            "INSERT INTO settings(key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![OFF, off],
        )?;
        Ok(())
    }

    pub fn is_off(&self) -> Result<bool> {
        let value: Option<i64> = self
            .conn
            .query_row("SELECT value FROM settings WHERE key = ?1", [OFF], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(value.is_some_and(|v| v != 0))
    }

    /// Counts a refusal of `status` for `log`: the same one again adds to the count and another
    /// starts it at 1. The log stops at `STOP_AFTER`. Returns the count.
    pub fn record_refusal(&self, log: Id, status: u16) -> Result<u32> {
        self.write(|tx| {
            tx.execute(
                "INSERT INTO refusals(log, status, count, stopped) VALUES (?1, ?2, 1, 0)
                 ON CONFLICT(log) DO UPDATE SET
                     count = CASE WHEN status = excluded.status THEN count + 1 ELSE 1 END,
                     status = excluded.status",
                params![log.hex(), status],
            )?;
            let n: u32 = tx.query_row(
                "SELECT count FROM refusals WHERE log = ?1",
                [log.hex()],
                |r| r.get(0),
            )?;
            tx.execute(
                "UPDATE refusals SET stopped = ?2 WHERE log = ?1",
                params![log.hex(), n >= STOP_AFTER],
            )?;
            Ok(n)
        })
    }

    /// A good answer: the count starts again. A log that has stopped stays stopped until `restart`.
    pub fn clear_refusals(&self, log: Id) -> Result<()> {
        self.conn.execute(
            "DELETE FROM refusals WHERE log = ?1 AND stopped = 0",
            [log.hex()],
        )?;
        Ok(())
    }

    /// How many refusals stopped `log`, if it has stopped.
    pub fn stopped(&self, log: Id) -> Result<Option<u32>> {
        Ok(self
            .conn
            .query_row(
                "SELECT count FROM refusals WHERE log = ?1 AND stopped = 1",
                [log.hex()],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Starts a stopped log again (`reset`).
    pub fn restart(&self, log: Id) -> Result<()> {
        self.conn
            .execute("DELETE FROM refusals WHERE log = ?1", [log.hex()])?;
        Ok(())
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
