//! Deletes and expiry, the port's: each in one transaction, then the store is vacuumed and its
//! WAL checkpointed and emptied, so the deleted bytes leave the file and the WAL. `secure_delete`
//! zeroes a deleted cell in place, but a page SQLite rebuilds during a delete keeps the old bytes
//! of the cells it moved in its gap; the vacuum writes every page again from the live rows.

use std::time::Duration;

use brain_index::db;
use brain_platform::clock::{Clock, SystemClock};
use rusqlite::{Transaction, TransactionBehavior};

use super::{Store, seconds};

/// How often, and how far apart, a checkpoint a reader blocks is tried before it is left for the
/// next delete or expiry.
const CHECKPOINT_RETRIES: u32 = 10;
const CHECKPOINT_PAUSE: Duration = Duration::from_millis(100);

/// The longest a stretch runs, in seconds: a segment left open ran no longer.
const LONGEST_STRETCH: i64 = 15 * 60;

impl Store {
    /// Deletes every segment that overlaps `[from, to)`, whole, and every mark in it, in one
    /// transaction; how many segments went. `from` and `to` are seconds since 1970. A segment with
    /// no length at `from` is in it, and an empty span holds nothing. A stretch whose last mark
    /// went is no longer marked. Once the delete commits it is not reported as failed: a vacuum or
    /// checkpoint that cannot finish leaves a `screen_purges` row for the next delete or expiry.
    pub fn delete_range(&self, from: i64, to: i64) -> rusqlite::Result<usize> {
        let (from, to) = (seconds(from)?, seconds(to)?);
        if from > to {
            return Err(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_MISUSE),
                Some(format!("the range starts at {from}, after its end {to}")),
            ));
        }
        let mut gone = 0;
        self.deleting(|tx| {
            gone = tx.execute(
                "DELETE FROM screen_segments WHERE ?1 < ?2 AND started_at < ?2
                 AND (ended_at IS NULL OR ended_at > ?1 OR started_at >= ?1)",
                [from, to],
            )?;
            let marks = tx.execute(
                "DELETE FROM screen_marks WHERE at >= ?1 AND at < ?2",
                [from, to],
            )?;
            // A stretch keeps its mark while a mark still falls on one of its segments.
            tx.execute(
                "UPDATE screen_segments SET marked = 0
                 WHERE marked = 1 AND stretch_id IS NOT NULL AND NOT EXISTS (
                     SELECT 1 FROM screen_marks m JOIN screen_segments t
                     ON t.stretch_id = screen_segments.stretch_id AND NOT t.private
                     WHERE t.started_at <= m.at AND m.at <= COALESCE(t.ended_at, m.at))",
                [],
            )?;
            Ok(gone + marks)
        })?;
        Ok(gone)
    }

    /// Removes the segments older than `before`, seconds since 1970, and the marks made before
    /// it; how many segments went. A segment counts by its end, or by its start while it is open:
    /// one open that long was left by a daemon that died. The capture job calls it with 90 days
    /// ago.
    pub fn expire(&self, before: i64) -> rusqlite::Result<usize> {
        let before = seconds(before)?;
        let mut segments = 0;
        self.deleting(|tx| {
            segments = tx.execute(
                "DELETE FROM screen_segments WHERE COALESCE(ended_at, started_at) < ?1",
                [before],
            )?;
            let marks = tx.execute("DELETE FROM screen_marks WHERE at < ?1", [before])?;
            Ok(segments + marks)
        })?;
        Ok(segments)
    }

    /// Ends every segment a daemon that died left open at the latest it can have run: the longest
    /// stretch after its start, the next segment's start, or now, whichever comes first. Too late
    /// an end deletes a little more when asked; too early a one keeps what a forget asked to go.
    /// How many. The capture job calls it when it starts, before its first sample.
    pub fn close_left_open(&self) -> rusqlite::Result<usize> {
        self.conn.execute(
            "UPDATE screen_segments AS s SET ended_at = max(s.started_at, min(
                 s.started_at + ?1,
                 COALESCE((SELECT min(n.started_at) FROM screen_segments n
                           WHERE n.started_at > s.started_at), ?2)))
             WHERE ended_at IS NULL",
            [LONGEST_STRETCH, SystemClock.now().as_second()],
        )
    }

    /// Whether a delete's bytes may still be in the file or its WAL.
    pub fn purge_pending(&self) -> rusqlite::Result<bool> {
        self.conn
            .query_row("SELECT EXISTS (SELECT 1 FROM screen_purges)", [], |r| {
                r.get(0)
            })
    }

    /// Runs `delete` in one transaction, synced in full, with a purge row when it removed
    /// anything; then tries every pending purge. Only the delete's own failure is an error.
    fn deleting(
        &self,
        delete: impl FnOnce(&Transaction) -> rusqlite::Result<usize>,
    ) -> rusqlite::Result<()> {
        self.conn.pragma_update(None, "synchronous", "FULL")?;
        let deleted = (|| {
            let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
            if delete(&tx)? > 0 {
                tx.execute(
                    "INSERT INTO screen_purges (requested_at) VALUES (?1)",
                    [SystemClock.now().as_second()],
                )?;
            }
            tx.commit()
        })();
        // Left at FULL if this fails, which syncs more and loses nothing.
        let _ = self.conn.pragma_update(None, "synchronous", "NORMAL");
        deleted?;
        // The delete holds; a purge that cannot finish stays pending, and `purge_pending` says so.
        let _ = self.retry_pending_purge();
        Ok(())
    }

    /// Vacuums the store, then checkpoints the WAL into the file and empties it; when both
    /// finished, the purge rows that were there before are done. A row written meanwhile stays.
    fn retry_pending_purge(&self) -> anyhow::Result<()> {
        let upto: i64 =
            self.conn
                .query_row("SELECT COALESCE(max(id), 0) FROM screen_purges", [], |r| {
                    r.get(0)
                })?;
        if upto == 0 || !self.purge()? {
            return Ok(());
        }
        self.conn
            .execute("DELETE FROM screen_purges WHERE id <= ?1", [upto])?;
        Ok(())
    }

    /// Whether the store was vacuumed and its WAL emptied. Another connection holding a lock or
    /// a read makes either busy, not slow: the connection waits for no lock while it tries, and
    /// gets its wait back after.
    fn purge(&self) -> anyhow::Result<bool> {
        let wait: i64 = self
            .conn
            .pragma_query_value(None, "busy_timeout", |r| r.get(0))?;
        self.conn.busy_timeout(Duration::ZERO)?;
        let done = self.vacuum_and_empty();
        self.conn.pragma_update(None, "busy_timeout", wait)?;
        done
    }

    /// A reader does not block the vacuum, only a writer does, and then the purge stays pending
    /// for the next delete or expiry. A reader blocks the checkpoint, which is tried again.
    fn vacuum_and_empty(&self) -> anyhow::Result<bool> {
        self.conn.execute_batch("VACUUM")?;
        for attempt in 0..=CHECKPOINT_RETRIES {
            if attempt > 0 {
                std::thread::sleep(CHECKPOINT_PAUSE);
            }
            if db::wal_emptied(&self.conn, "main")? {
                return Ok(true);
            }
        }
        Ok(false)
    }
}
