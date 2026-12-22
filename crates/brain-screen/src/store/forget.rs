//! Deletes and expiry, the port's: each in one transaction, then a checkpoint so the deleted bytes
//! leave the WAL as well as the file. `secure_delete` is on for every brain database, so a deleted
//! row's bytes are zeroed in place rather than left in a free page.

use std::time::Duration;

use brain_index::db;
use brain_platform::clock::{Clock, SystemClock};
use rusqlite::{Transaction, TransactionBehavior};

use super::Store;

/// How often, and how far apart, a checkpoint a reader blocks is tried before it is left for the
/// next delete or expiry.
const CHECKPOINT_RETRIES: u32 = 10;
const CHECKPOINT_PAUSE: Duration = Duration::from_millis(100);

impl Store {
    /// Deletes every segment that overlaps `[from, to)`, whole, and every mark in it, in one
    /// transaction. A segment with no length at `from` is in it. Once the delete commits it is
    /// not reported as failed: a checkpoint a reader blocks, or one that fails, leaves a
    /// `screen_purges` row for the next delete or expiry to finish.
    pub fn delete_range(&self, from: i64, to: i64) -> rusqlite::Result<()> {
        if from > to {
            return Err(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_MISUSE),
                Some(format!("the range starts at {from}, after its end {to}")),
            ));
        }
        self.deleting(|tx| {
            let segments = tx.execute(
                "DELETE FROM screen_segments WHERE started_at < ?2
                 AND (ended_at IS NULL OR ended_at > ?1 OR started_at >= ?1)",
                [from, to],
            )?;
            let marks = tx.execute(
                "DELETE FROM screen_marks WHERE at >= ?1 AND at < ?2",
                [from, to],
            )?;
            Ok(segments + marks)
        })
        .map(drop)
    }

    /// Removes the segments older than `before`, and the marks made before it; how many segments
    /// went. A segment counts by its end, or by its start while it is open: one open that long was
    /// left by a daemon that died, since a stretch closes within minutes. The capture job calls it
    /// with 90 days ago.
    pub fn expire(&self, before: i64) -> rusqlite::Result<usize> {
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

    /// Ends every segment a daemon that died left open, where it began, since nothing says how
    /// long it ran; how many. The capture job calls it when it starts, before its first sample.
    pub fn close_left_open(&self) -> rusqlite::Result<usize> {
        self.conn.execute(
            "UPDATE screen_segments SET ended_at = started_at WHERE ended_at IS NULL",
            [],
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
            // A sample in flight drops its write, even when the span held nothing yet.
            tx.execute("UPDATE screen_version SET n = n + 1", [])?;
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

    /// Checkpoints the WAL into the file and empties it; on success the purge rows that were there
    /// before it are done. A row written during the checkpoint stays for the next one.
    fn retry_pending_purge(&self) -> anyhow::Result<()> {
        let upto: i64 =
            self.conn
                .query_row("SELECT COALESCE(max(id), 0) FROM screen_purges", [], |r| {
                    r.get(0)
                })?;
        if upto == 0 || !self.checkpoint()? {
            return Ok(());
        }
        self.conn
            .execute("DELETE FROM screen_purges WHERE id <= ?1", [upto])?;
        Ok(())
    }

    /// Whether the WAL was emptied. A reader holding it makes the checkpoint busy, not slow: the
    /// connection waits for no lock while it tries, and gets its wait back after.
    fn checkpoint(&self) -> anyhow::Result<bool> {
        let wait: i64 = self
            .conn
            .pragma_query_value(None, "busy_timeout", |r| r.get(0))?;
        self.conn.busy_timeout(Duration::ZERO)?;
        let mut emptied = db::wal_emptied(&self.conn, "main");
        for _ in 0..CHECKPOINT_RETRIES {
            if !matches!(emptied, Ok(false)) {
                break;
            }
            std::thread::sleep(CHECKPOINT_PAUSE);
            emptied = db::wal_emptied(&self.conn, "main");
        }
        self.conn.pragma_update(None, "busy_timeout", wait)?;
        emptied
    }
}
