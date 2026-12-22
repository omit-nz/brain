//! Stand-in for Task 5a's store and Task 5b's deletes, to their interfaces: the one door to
//! `files::SCREEN`. Task 4's keyed opener is not under Task 6a, so this opens the file through the
//! plain opener once the key reads; Task 5a's store opens it keyed.

use brain_index::db::{self, Durability, Migrations};
use brain_index::files;
use brain_platform::dirs::Dirs;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use crate::keys::Keys;
use crate::rules::{Kind, Lists, Never};

pub const MIGRATIONS: &Migrations = &Migrations {
    namespace: "screen",
    steps: &[
        (
            "0001_screen",
            include_str!("../migrations/screen/0001_screen.sql"),
        ),
        (
            "0002_capture",
            include_str!("../migrations/screen/0002_capture.sql"),
        ),
    ],
};

/// What brain keeps of what was on screen. Nothing here returns a title, an address or an app
/// name of a segment to its caller.
pub struct Store {
    conn: Connection,
}

impl Store {
    /// Whether the store was ever made in the data folder of `dirs`.
    pub fn exists(dirs: &Dirs) -> bool {
        dirs.data.join(files::SCREEN).is_file()
    }

    pub fn open(dirs: &Dirs, keys: &(impl Keys + ?Sized)) -> anyhow::Result<Store> {
        if keys.load()?.is_none() {
            anyhow::bail!("the screen record's key is missing");
        }
        let path = dirs.data.join(files::SCREEN);
        let conn = db::open(&path, MIGRATIONS, Durability::Normal)?;
        Ok(Store { conn })
    }

    /// For the crate's own writers, each in its own transaction.
    pub(crate) fn begin(&self) -> rusqlite::Result<Transaction<'_>> {
        Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)
    }

    /// Whether the person said yes to capture. A setting that cannot be read is off.
    pub fn enabled(&self) -> bool {
        let on: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM screen_settings WHERE key = 'enabled'",
                [],
                |r| r.get(0),
            )
            .optional()
            .unwrap_or(None);
        on.as_deref() == Some("1")
    }

    pub fn set_enabled(&self, on: bool) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO screen_settings (key, value) VALUES ('enabled', ?1)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            [if on { "1" } else { "0" }],
        )?;
        Ok(())
    }

    pub fn pause(&self, now: i64, until: i64, reason: &str) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO screen_pauses (started_at, ended_at, reason) VALUES (?1, ?2, ?3)",
            params![now, until, reason],
        )?;
        Ok(())
    }

    pub fn paused_until(&self, now: i64) -> rusqlite::Result<Option<i64>> {
        self.conn.query_row(
            "SELECT max(ended_at) FROM screen_pauses
             WHERE started_at <= ?1 AND ended_at > ?1",
            [now],
            |r| r.get(0),
        )
    }

    /// A request row the daemon folds onto the stretch `at` falls in.
    pub fn mark(&self, at: i64, tag: Option<&str>) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO screen_marks (at, tag) VALUES (?1, ?2)",
            params![at, tag],
        )?;
        Ok(())
    }

    /// Deletes the segments and marks in `[from, to)`, in one transaction.
    pub fn delete_range(&self, from: i64, to: i64) -> rusqlite::Result<()> {
        let tx = self.begin()?;
        tx.execute(
            "DELETE FROM screen_segments
             WHERE started_at < ?2 AND (ended_at IS NULL OR ended_at > ?1)",
            [from, to],
        )?;
        tx.execute(
            "DELETE FROM screen_marks WHERE at >= ?1 AND at < ?2",
            [from, to],
        )?;
        tx.execute("INSERT INTO screen_purges (requested_at) VALUES (?1)", [to])?;
        tx.commit()
    }

    /// Removes the segments that ended before `before`.
    pub fn expire(&self, before: i64) -> rusqlite::Result<usize> {
        self.conn.execute(
            "DELETE FROM screen_segments WHERE ended_at IS NOT NULL AND ended_at < ?1",
            [before],
        )
    }

    /// Whether a delete's bytes may still be in the file.
    pub fn purge_pending(&self) -> rusqlite::Result<bool> {
        self.conn
            .query_row("SELECT EXISTS (SELECT 1 FROM screen_purges)", [], |r| {
                r.get(0)
            })
    }
}

/// The stand-in keeps no never list and no sensitive entry turned on.
impl Lists for Store {
    fn never(&self) -> anyhow::Result<Vec<Never>> {
        Ok(Vec::new())
    }

    fn sensitive_on(&self) -> anyhow::Result<Vec<(Kind, String)>> {
        Ok(Vec::new())
    }
}
