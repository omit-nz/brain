//! Deletes and expiry, the port's: each in one transaction, then a checkpoint so the deleted bytes
//! leave the WAL as well as the file. `secure_delete` is on for every brain database, so a deleted
//! row's bytes are zeroed in place rather than left in a free page.

use std::time::Duration;

use brain_index::db;
use brain_platform::clock::{Clock, SystemClock};
use rusqlite::{Connection, Transaction, TransactionBehavior};

use super::{MIGRATIONS, Store};

/// How often, and how far apart, a checkpoint a reader blocks is tried before it is left for the
/// next delete or expiry.
const CHECKPOINT_RETRIES: u32 = 10;
const CHECKPOINT_PAUSE: Duration = Duration::from_millis(100);

impl Store {
    /// Deletes every segment that overlaps `[from, to)`, whole, and every mark in it, in one
    /// transaction. A checkpoint a reader blocks is not an error: it leaves a `screen_purges` row
    /// for the next delete or expiry to finish.
    pub fn delete_range(&self, from: i64, to: i64) -> rusqlite::Result<()> {
        if from > to {
            return Err(misuse(format!(
                "the range starts at {from}, after its end {to}"
            )));
        }
        self.deleting(|tx| {
            let segments = tx.execute(
                "DELETE FROM screen_segments
                 WHERE started_at < ?2 AND (ended_at IS NULL OR ended_at > ?1)",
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

    /// Removes the segments that ended before `before`, and the marks made before it; how many
    /// segments went. The capture job calls it with 90 days ago.
    pub fn expire(&self, before: i64) -> rusqlite::Result<usize> {
        let mut segments = 0;
        self.deleting(|tx| {
            segments = tx.execute(
                "DELETE FROM screen_segments WHERE ended_at IS NOT NULL AND ended_at < ?1",
                [before],
            )?;
            let marks = tx.execute("DELETE FROM screen_marks WHERE at < ?1", [before])?;
            Ok(segments + marks)
        })?;
        Ok(segments)
    }

    /// Whether a delete's bytes may still be in the file or its WAL.
    pub fn purge_pending(&self) -> rusqlite::Result<bool> {
        self.conn
            .query_row("SELECT EXISTS (SELECT 1 FROM screen_purges)", [], |r| {
                r.get(0)
            })
    }

    /// Runs `delete` in one transaction, synced in full, with a purge row when it removed
    /// anything; then tries every pending purge.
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
        self.conn.pragma_update(None, "synchronous", "NORMAL")?;
        deleted?;
        self.retry_pending_purge()
    }

    /// Checkpoints the WAL into the file and empties it; on success the purge rows that were there
    /// before it are done. A row written during the checkpoint stays for the next one.
    fn retry_pending_purge(&self) -> rusqlite::Result<()> {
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

    /// Whether the checkpoint finished. It runs on a connection of its own that waits for no lock,
    /// so a reader holding the WAL makes it busy, not slow.
    fn checkpoint(&self) -> rusqlite::Result<bool> {
        let conn = db::open_keyed(&self.path, MIGRATIONS, &self.key)
            .map_err(|e| misuse(format!("{e:#}")))?;
        conn.busy_timeout(Duration::ZERO)?;
        let mut retries = 0;
        while checkpoint_busy(&conn)? {
            if retries == CHECKPOINT_RETRIES {
                return Ok(false);
            }
            retries += 1;
            std::thread::sleep(CHECKPOINT_PAUSE);
        }
        Ok(true)
    }
}

fn checkpoint_busy(conn: &Connection) -> rusqlite::Result<bool> {
    match conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
        r.get::<_, i64>(0)
    }) {
        Ok(busy) => Ok(busy == 1),
        Err(rusqlite::Error::SqliteFailure(e, _))
            if matches!(
                e.code,
                rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
            ) =>
        {
            Ok(true)
        }
        Err(e) => Err(e),
    }
}

fn misuse(message: String) -> rusqlite::Error {
    rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_MISUSE),
        Some(message),
    )
}
