//! `sync.db`: what team sync cannot read again from anywhere else, in its own file so a release
//! before this one keeps working on the same data folder. Never rebuilt: a log's high-water mark
//! and applied cursor, the control entries, which folder a log is, a row for each synced file with
//! its merge base, and the person's yes, the wipe and the refusals that must outlive a restart.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use brain_index::db::{self, Durability, Migrations};
use brain_wire::{Entry, Head, Id, Wire};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

pub const MIGRATIONS: &Migrations = &Migrations {
    namespace: "sync",
    steps: &[
        ("0001_sync", include_str!("../migrations/0001_sync.sql")),
        (
            "0002_state_machines",
            include_str!("../migrations/0002_state_machines.sql"),
        ),
    ],
};

/// How many times in a row a log may get the same refusal before it stops. The CHECK of `refusals`
/// in `0002_state_machines.sql` holds the same number.
pub const STOP_AFTER: u32 = 5;

/// How long a write of the mark hook waits for `sync.db`.
const MARK_WAIT: Duration = Duration::from_millis(50);

const OFF: &str = "off";
const RESETS: &str = "resets";
/// Of the team, as the last pass read them: how many owners it has, and when a recovery that waits
/// is released, in milliseconds.
const OWNERS: &str = "owners";
const RELEASE: &str = "release";
/// Of the team log: how many owners' computers the relay keeps from being an owner's.
const KEPT: &str = "kept";
/// Set while a recovery begun on this computer is unfinished. No pass runs then.
const RECOVERING: &str = "recovering";
/// Before the id of a log that waits for the recovery kit.
const WAITS: &str = "waits ";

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

    /// `open` for the hook that marks a write brain made: it never makes or migrates the file,
    /// and waits at most 50 ms for it, so a first sync holding it leaves the mark dropped and the
    /// save unheld. A `sync.db` that is not there is an error.
    pub fn open_for_mark(path: &Path) -> Result<State> {
        let conn = db::open_for_note(path, MARK_WAIT)?.context("there is no sync.db")?;
        Ok(State { conn })
    }

    /// A write that is all of its statements or none.
    fn write<T>(&self, body: impl FnOnce(&Transaction<'_>) -> Result<T>) -> Result<T> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let out = body(&tx)?;
        tx.commit()?;
        Ok(out)
    }

    /// The folder `sync.db` is in: brain's data folder.
    pub fn data_dir(&self) -> Result<PathBuf> {
        let path = self.conn.path().filter(|p| !p.is_empty());
        let parent = path.and_then(|p| Path::new(p).parent());
        Ok(parent.context("sync.db is not a file")?.to_path_buf())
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

    /// Raises the high-water mark to `head`; a head no higher is not recorded, and a different hash
    /// at the sequence already held is not recorded either, with no signal. Whether a head is a
    /// fork is for the caller to judge before it asks: it compares `high_water` with the head and
    /// raises `log::SyncError::Forked` itself.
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

    /// Moves the applied cursor forward to `seq`; it never goes back, it does not pass the high
    /// water (the caller raises that first) and it does not pass a file whose row is not marked
    /// written.
    pub fn set_cursor(&self, log: Id, seq: u64) -> Result<()> {
        self.write(|tx| set_cursor(tx, log, seq))
    }

    /// Keeps a control entry of a log. One already held at its sequence stays as it was. False
    /// means a different entry is held at that sequence: the relay changed history, and the caller
    /// raises `log::SyncError::Forked`.
    pub fn put_control(&self, entry: &Entry) -> Result<bool> {
        self.write(|tx| {
            let bytes = entry.to_bytes();
            tx.execute(
                "INSERT OR IGNORE INTO control(log, seq, entry) VALUES (?1, ?2, ?3)",
                params![entry.log.hex(), int(entry.seq)?, bytes],
            )?;
            let held: Vec<u8> = tx.query_row(
                "SELECT entry FROM control WHERE log = ?1 AND seq = ?2",
                params![entry.log.hex(), int(entry.seq)?],
                |r| r.get(0),
            )?;
            Ok(held == bytes)
        })
    }

    /// Drops everything held of `log` but its folder: its head, its cursor, its control entries
    /// and its file rows, in one transaction. A fork is driven out by this and a pull from the
    /// start (`reset`), and so is a removed computer's way back in.
    pub fn forget_log(&self, log: Id) -> Result<()> {
        self.write(|tx| {
            for table in ["logs", "control", "files"] {
                tx.execute(&format!("DELETE FROM {table} WHERE log = ?1"), [log.hex()])?;
            }
            Ok(())
        })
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

    /// Every log with control entries held here, the team log among them, in id order. A folder a
    /// teammate granted is one of them once it has been pulled, mapped to a folder or not.
    pub fn logs(&self) -> Result<Vec<Id>> {
        let mut stmt = self
            .conn
            .prepare("SELECT DISTINCT log FROM control ORDER BY log")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        rows.map(|log| id(&log?)).collect()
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

    /// Drops every file row of `log`, merge bases and all, and its folder: the end of a wipe,
    /// which keeps the control entries its receipt is sealed with.
    pub fn forget_files(&self, log: Id) -> Result<()> {
        self.write(|tx| {
            for table in ["files", "folders"] {
                tx.execute(&format!("DELETE FROM {table} WHERE log = ?1"), [log.hex()])?;
            }
            Ok(())
        })
    }

    /// Folds the write-ahead log into the file and empties it, so a cleared merge base or a
    /// dropped row leaves it too. A reader still holding an older snapshot keeps the log, and then
    /// this is an error: the text a wipe meant to forget is still in it.
    pub fn forget_wal(&self) -> Result<()> {
        if !db::wal_emptied(&self.conn, "main").context("emptying the write-ahead log")? {
            bail!(
                "a reader holds the write-ahead log, so text that was deleted may still be in it"
            );
        }
        Ok(())
    }

    /// Sets one setting, or drops it.
    fn set(&self, key: &str, value: Option<i64>) -> Result<()> {
        match value {
            Some(value) => self.conn.execute(
                "INSERT INTO settings(key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, value],
            )?,
            None => self
                .conn
                .execute("DELETE FROM settings WHERE key = ?1", [key])?,
        };
        Ok(())
    }

    fn setting(&self, key: &str) -> Result<Option<i64>> {
        let sql = "SELECT value FROM settings WHERE key = ?1";
        Ok(self.conn.query_row(sql, [key], |r| r.get(0)).optional()?)
    }

    pub fn set_off(&self, off: bool) -> Result<()> {
        self.set(OFF, Some(off.into()))
    }

    /// Notes how many owners the team has, for `status`, which reads no log.
    pub fn set_owners(&self, owners: usize) -> Result<()> {
        self.set(OWNERS, Some(i64::try_from(owners)?))
    }

    pub fn owners(&self) -> Result<Option<u64>> {
        self.setting(OWNERS)?.map(count).transpose()
    }

    /// Notes how many owners' computers the relay does not list as an owner's.
    pub fn set_kept_owners(&self, kept: usize) -> Result<()> {
        self.set(KEPT, Some(i64::try_from(kept)?))
    }

    pub fn kept_owners(&self) -> Result<u64> {
        Ok(self.setting(KEPT)?.map(count).transpose()?.unwrap_or(0))
    }

    /// Notes when the recovery that waits is released, or that none waits.
    pub fn set_release_ms(&self, release_ms: Option<u64>) -> Result<()> {
        self.set(RELEASE, release_ms.map(int).transpose()?)
    }

    pub fn release_ms(&self) -> Result<Option<u64>> {
        self.setting(RELEASE)?.map(count).transpose()
    }

    pub fn set_recovering(&self, recovering: bool) -> Result<()> {
        self.set(RECOVERING, recovering.then_some(1))
    }

    pub fn recovering(&self) -> Result<bool> {
        Ok(self.setting(RECOVERING)?.is_some())
    }

    /// Notes whether `log` waits for a change that takes the recovery kit.
    pub fn set_waits_for_kit(&self, log: Id, waits: bool) -> Result<()> {
        self.set(&format!("{WAITS}{}", log.hex()), waits.then_some(1))
    }

    /// Every log that waits for the recovery kit, the team log among them, in id order.
    pub fn waiting_for_kit(&self) -> Result<Vec<Id>> {
        let mut stmt = self
            .conn
            .prepare("SELECT substr(key, ?2) FROM settings WHERE key GLOB ?1 ORDER BY key")?;
        let after = i64::try_from(WAITS.len() + 1)?;
        let rows = stmt.query_map(params![format!("{WAITS}*"), after], |r| {
            r.get::<_, String>(0)
        })?;
        rows.map(|log| id(&log?)).collect()
    }

    /// Counts a folder set aside, so that a running sync sees it and starts over.
    pub fn count_reset(&self) -> Result<()> {
        self.conn.execute(
            "INSERT INTO settings(key, value) VALUES (?1, 1)
             ON CONFLICT(key) DO UPDATE SET value = value + 1",
            params![RESETS],
        )?;
        Ok(())
    }

    /// How many folders have been set aside.
    pub fn resets(&self) -> Result<i64> {
        Ok(self.setting(RESETS)?.unwrap_or(0))
    }

    pub fn is_off(&self) -> Result<bool> {
        Ok(self.setting(OFF)?.is_some_and(|v| v != 0))
    }

    /// Counts a refusal of `status` for `log`: the same one again adds to the count and another
    /// starts it at 1. The log stops at `STOP_AFTER` and stays stopped, its count as it was, until
    /// `restart`. Returns the count.
    pub fn record_refusal(&self, log: Id, status: u16) -> Result<u32> {
        Ok(self.conn.query_row(
            "INSERT INTO refusals(log, status, count, stopped) VALUES (?1, ?2, 1, 0)
             ON CONFLICT(log) DO UPDATE SET
                 count = CASE WHEN stopped = 1 THEN count
                              WHEN status = excluded.status THEN count + 1
                              ELSE 1 END,
                 stopped = stopped = 1 OR (status = excluded.status AND count + 1 >= ?3),
                 status = excluded.status
             RETURNING count",
            params![log.hex(), status, STOP_AFTER],
            |r| r.get(0),
        )?)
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

    /// The refusal that stopped `log`, if it has stopped.
    pub(crate) fn stopped_status(&self, log: Id) -> Result<Option<u16>> {
        Ok(self
            .conn
            .query_row(
                "SELECT status FROM refusals WHERE log = ?1 AND stopped = 1",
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
    let high: Option<Option<i64>> = tx
        .query_row(
            "SELECT high_seq FROM logs WHERE log = ?1",
            [log.hex()],
            |r| r.get(0),
        )
        .optional()?;
    if int(seq)? > high.flatten().unwrap_or(0) {
        bail!("the cursor of a log does not pass its high-water mark");
    }
    let unwritten: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM files WHERE log = ?1 AND written = 0 AND version <= ?2)",
        params![log.hex(), int(seq)?],
        |r| r.get(0),
    )?;
    if unwritten {
        bail!("the cursor of a log does not pass a file that is not written yet");
    }
    tx.execute(
        "INSERT INTO logs(log, cursor) VALUES (?1, ?2)
         ON CONFLICT(log) DO UPDATE SET cursor = max(cursor, excluded.cursor)",
        params![log.hex(), int(seq)?],
    )?;
    Ok(())
}
