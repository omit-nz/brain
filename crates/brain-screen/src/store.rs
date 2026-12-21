//! The screen store's one door. A closed segment becomes hours here, and a delete takes the hours
//! of its time with it, so no copy of a segment outlives it (R13). Times are seconds since 1970.

use std::path::Path;

use brain_hours::Hours;
use brain_index::db::{self, Durability, Migrations};
use rusqlite::{Connection, OptionalExtension, params};

use crate::hours::{self, Closed, ToHours};

pub const MIGRATIONS: &Migrations = &Migrations {
    namespace: "screen",
    steps: &[(
        "0001_screen",
        include_str!("../migrations/screen/0001_screen.sql"),
    )],
};

/// A segment as the capture opens it: the app's id, the scrubbed title and address, when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSegment {
    pub bundle_id: String,
    pub title: String,
    pub url: String,
    pub started_at: i64,
    pub private: bool,
}

/// What brain keeps of what was on screen. Nothing here returns a title, an address or an app
/// name to its caller.
pub struct Store {
    conn: Connection,
}

impl Store {
    /// Opens the store at `path`, making it owner-only.
    pub fn open(path: &Path) -> anyhow::Result<Store> {
        let conn = db::open(path, MIGRATIONS, Durability::Normal)?;
        Ok(Store { conn })
    }

    pub fn open_segment(&self, s: &NewSegment) -> anyhow::Result<i64> {
        self.conn.execute(
            "INSERT INTO screen_segments (bundle_id, title, url, started_at, private)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![s.bundle_id, s.title, s.url, s.started_at, s.private],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Closes segment `id` at `ended_at` and places its time by the rules: brain's own capture
    /// counts hours from its first closed segment on. A segment already closed, or gone, is left.
    /// What it placed: the spans written on a client.
    pub fn close(&self, id: i64, ended_at: i64, to: &ToHours, now_ms: i64) -> anyhow::Result<u32> {
        let changed = self.conn.execute(
            "UPDATE screen_segments SET ended_at = max(?2, started_at)
             WHERE id = ?1 AND ended_at IS NULL",
            params![id, ended_at],
        )?;
        if changed == 0 {
            return Ok(0);
        }
        let seg = self.closed(id)?;
        hours::took_over_at(to.hours, seg.started_at)?;
        hours::closed(to, &format!("seg:screen:{id}"), &seg, now_ms)
    }

    /// Moves in one closed row of the older capture's file, by its id there, and places its time
    /// under the key the bridge placed that row under: a row the bridge counted is counted once.
    /// A row that ends after brain's own capture took over is moved and not counted, since that
    /// time is brain's own. A row moved before is not moved again, though its segment was deleted
    /// since. Whether it was moved now.
    pub fn move_in(
        &self,
        source_id: &str,
        s: &NewSegment,
        ended_at: i64,
        to: &ToHours,
        now_ms: i64,
    ) -> anyhow::Result<bool> {
        let tx = self.conn.unchecked_transaction()?;
        let new = tx.execute(
            "INSERT OR IGNORE INTO history_moved (source_id) VALUES (?1)",
            [source_id],
        )?;
        if new == 0 {
            return Ok(false);
        }
        tx.execute(
            "INSERT INTO screen_segments (bundle_id, title, url, started_at, ended_at, private)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                s.bundle_id,
                s.title,
                s.url,
                s.started_at,
                ended_at,
                s.private
            ],
        )?;
        let seg = self.closed(tx.last_insert_rowid())?;
        if hours::took_over(to.hours)?.is_none_or(|since| seg.ended_at * 1000 <= since) {
            hours::closed(to, &format!("seg:old:{source_id}"), &seg, now_ms)?;
        }
        tx.commit()?;
        Ok(true)
    }

    /// Deletes every segment in `start..end` and, first, the hours of that time in weeks still
    /// open: a reviewed week keeps what the person said was right. How many segments went.
    pub fn forget(&self, start: i64, end: i64, hours: &Hours) -> anyhow::Result<usize> {
        hours::forget(hours, start, end)?;
        Ok(self.conn.execute(
            "DELETE FROM screen_segments
             WHERE started_at < ?2 AND coalesce(ended_at, started_at) >= ?1",
            params![start, end],
        )?)
    }

    fn closed(&self, id: i64) -> anyhow::Result<Closed> {
        let seg = self
            .conn
            .query_row(
                "SELECT bundle_id, title, url, started_at, ended_at, private
                 FROM screen_segments WHERE id = ?1 AND ended_at IS NOT NULL",
                [id],
                |r| {
                    Ok(Closed {
                        bundle_id: r.get::<_, Option<String>>(0)?.unwrap_or_default(),
                        title: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                        url: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                        started_at: r.get(3)?,
                        ended_at: r.get(4)?,
                        private: r.get(5)?,
                    })
                },
            )
            .optional()?;
        seg.ok_or_else(|| anyhow::anyhow!("segment {id} is not closed"))
    }
}
