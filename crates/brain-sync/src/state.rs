//! `sync.db`: what team sync cannot read again from anywhere else, in its own file so a release
//! before this one keeps working on the same data folder. Never rebuilt: a log's high-water mark
//! and applied cursor, the control entries, which folder a log is, a row for each synced file with
//! its merge base, the person's yes, who an owner let into a folder, and the wipe and the refusals
//! that must outlive a restart.

use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use brain_index::db::{self, Durability, Migrations};
use brain_note::norm::{normalise, within};
use brain_note::rel_key;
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
        ("0003_let_in", include_str!("../migrations/0003_let_in.sql")),
        (
            "0004_waiting",
            include_str!("../migrations/0004_waiting.sql"),
        ),
        (
            "0005_vault_folders",
            include_str!("../migrations/0005_vault_folders.sql"),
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

mod files;
mod wipe;

pub use files::{FileRow, Intent, Origin, Word};
pub use wipe::WipeRecord;

pub struct State {
    conn: Connection,
}

/// A folder of a vault, as a caller gives it: the vault by its id, where that vault is now, and
/// the folder in it, empty for the whole vault.
#[derive(Debug, Clone, Copy)]
pub struct VaultFolder<'a> {
    pub vault: &'a str,
    pub root: &'a Path,
    pub path: &'a Path,
}

/// The folder a log is, as `sync.db` keeps it: the vault's id and the path in that vault. Where
/// the vault is stays with brain's record, so a vault that moves changes nothing here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub vault: String,
    pub path: PathBuf,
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

    /// `open` for a `sync.db` that is there: none, and nothing made, where it is not, as once the
    /// team is left.
    pub fn open_existing(path: &Path) -> Result<Option<State>> {
        let conn = db::open_existing(path, MIGRATIONS, Durability::Full)?;
        Ok(conn.map(|conn| State { conn }))
    }

    /// `open` for the hook that marks a write brain made, and for a pass asking whether sync is
    /// still on: it never makes or migrates the file, and waits at most 50 ms for it, so a first
    /// sync holding it leaves the mark dropped and the save unheld. A `sync.db` that is not there
    /// is an error.
    pub fn open_for_mark(path: &Path) -> Result<State> {
        let conn = db::open_current(path, MIGRATIONS, Durability::Full, MARK_WAIT)?;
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

    /// The last entry of `log` this computer wrote and finished recording, 0 before any.
    pub(crate) fn sent(&self, log: Id) -> Result<u64> {
        let seq: Option<i64> = self
            .conn
            .query_row("SELECT sent FROM logs WHERE log = ?1", [log.hex()], |r| {
                r.get(0)
            })
            .optional()?;
        seq.map_or(Ok(0), count)
    }

    /// Says what `sent` answers, on a log whose high water is held.
    pub(crate) fn set_sent(&self, log: Id, seq: u64) -> Result<()> {
        self.conn.execute(
            "UPDATE logs SET sent = max(sent, ?2) WHERE log = ?1",
            params![log.hex(), int(seq)?],
        )?;
        Ok(())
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
    /// written, unless what the log says of that file is kept in `waiting`.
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
            for table in ["logs", "control", "files", "waiting"] {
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

    /// Whether the folder is, holds or is inside the folder of another log, there now or away:
    /// the notes of one would go to the people of the other. Every spelling of a folder is that
    /// folder, and one with no one spelling is taken: with `..`, or not named from the vault's
    /// root. Every folder is taken while a folder of another vault is shared: two vaults may lie in
    /// one another, and where the other one is may not be known.
    pub fn is_taken(&self, log: Id, at: VaultFolder<'_>) -> Result<bool> {
        let whole = |path: &Path| normalise(&at.root.join(path));
        let mut parts = at.path.components();
        let down = parts.all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
        let Some(path) = whole(at.path).filter(|_| down) else {
            return Ok(true);
        };
        Ok(self.folders()?.iter().any(|(other, held)| {
            let meet = |held: String| within(&path, &held) || within(&held, &path);
            held.vault != at.vault || (*other != log && whole(&held.path).is_none_or(meet))
        }))
    }

    /// Maps `log` to the folder it is on this computer, replacing the folder it had. A folder that
    /// `is_taken` is refused.
    pub fn set_folder(&self, log: Id, at: VaultFolder<'_>) -> Result<()> {
        ensure!(
            !self.is_taken(log, at)?,
            "the folder is shared as another one"
        );
        // Kept with `/` on every system.
        let path = rel_key(Path::new(text(at.path)?));
        self.conn.execute(
            "INSERT INTO folders(log, vault, path) VALUES (?1, ?2, ?3)
             ON CONFLICT(log) DO UPDATE SET vault = excluded.vault, path = excluded.path",
            params![log.hex(), at.vault, path],
        )?;
        Ok(())
    }

    pub fn folder(&self, log: Id) -> Result<Option<Place>> {
        let mut folders = self.folders()?.into_iter();
        Ok(folders
            .find(|(held, _)| *held == log)
            .map(|(_, place)| place))
    }

    /// The folder of each log that has one, in any vault.
    pub fn folders(&self) -> Result<Vec<(Id, Place)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT log, vault, path FROM folders ORDER BY log")?;
        let rows = stmt.query_map([], |r| {
            let log: String = r.get(0)?;
            let (vault, path): (String, String) = (r.get(1)?, r.get(2)?);
            Ok((log, vault, path))
        })?;
        rows.map(|row| {
            let (log, vault, path) = row?;
            let path = PathBuf::from(path);
            Ok((id(&log)?, Place { vault, path }))
        })
        .collect()
    }

    /// The folder of each log that has one in the vault `vault`, by its path there.
    pub fn folders_of(&self, vault: &str) -> Result<Vec<(Id, PathBuf)>> {
        let folders = self.folders()?.into_iter();
        let here = folders.filter(|(_, place)| place.vault == vault);
        Ok(here.map(|(log, place)| (log, place.path)).collect())
    }

    /// Replaces who an owner let into the folder `log`, each with the entry it is listed since.
    pub(crate) fn set_let_in(&self, log: Id, devices: &[(brain_seal::Id, u64)]) -> Result<()> {
        self.write(|tx| {
            tx.execute("DELETE FROM let_in WHERE log = ?1", [log.hex()])?;
            let mut put =
                tx.prepare("INSERT INTO let_in(log, device, since) VALUES (?1, ?2, ?3)")?;
            for (device, since) in devices {
                put.execute(params![log.hex(), Id(*device).hex(), int(*since)?])?;
            }
            Ok(())
        })
    }

    pub(crate) fn let_in(&self, log: Id) -> Result<Vec<(brain_seal::Id, u64)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT device, since FROM let_in WHERE log = ?1")?;
        let rows = stmt.query_map([log.hex()], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })?;
        rows.map(|row| {
            let (device, since) = row?;
            Ok((id(&device)?.0, count(since)?))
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
            for table in ["files", "waiting", "folders", "let_in"] {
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

    pub fn set_off(&self, off: bool) -> Result<()> {
        self.conn.execute(
            "INSERT INTO settings(key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![OFF, off],
        )?;
        Ok(())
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
        let value: Option<i64> = self
            .conn
            .query_row("SELECT value FROM settings WHERE key = ?1", [RESETS], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(value.unwrap_or(0))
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
    /// starts it at 1. The log stops at `STOP_AFTER` and stays stopped, its status and count as they
    /// were, until `restart`. Returns the count.
    pub fn record_refusal(&self, log: Id, status: u16) -> Result<u32> {
        Ok(self.conn.query_row(
            "INSERT INTO refusals(log, status, count, stopped) VALUES (?1, ?2, 1, 0)
             ON CONFLICT(log) DO UPDATE SET
                 count = CASE WHEN stopped = 1 THEN count
                              WHEN status = excluded.status THEN count + 1
                              ELSE 1 END,
                 stopped = stopped = 1 OR (status = excluded.status AND count + 1 >= ?3),
                 status = CASE WHEN stopped = 1 THEN status ELSE excluded.status END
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
        "SELECT EXISTS(SELECT 1 FROM files WHERE log = ?1 AND written = 0 AND version <= ?2
             AND file NOT IN (SELECT file FROM waiting WHERE log = ?1))",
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
