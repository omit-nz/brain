//! Deletes and expiry, the port's: each in one transaction, then the store is vacuumed and its
//! WAL checkpointed and emptied, so the deleted bytes leave the file and the WAL. `secure_delete`
//! zeroes a deleted cell in place, but a page SQLite rebuilds during a delete keeps the old bytes
//! of the cells it moved in its gap; the vacuum writes every page again from the live rows.

use std::time::Duration;

use brain_index::db;
use brain_platform::clock::{Clock, SystemClock};
use rusqlite::{ErrorCode, Transaction, TransactionBehavior};

use super::{Store, seconds};

/// How often, and how far apart, a vacuum a writer blocks or a checkpoint a reader blocks is tried
/// before it is left for the next delete or expiry.
const CHECKPOINT_RETRIES: u32 = 10;
const CHECKPOINT_PAUSE: Duration = Duration::from_millis(100);

/// The longest a stretch runs, in seconds, and how often the capture job samples the window in
/// front. It ends a stretch at the first sample at or past `LONGEST_SECS` and closes a segment up
/// to one sample after its last, so a stretch's segment runs no longer than their sum. The capture
/// job takes these, not numbers of its own.
pub const LONGEST_SECS: i64 = 15 * 60;
pub const SAMPLE_SECS: i64 = 10;

/// The latest a stretch's segment ends after it starts. A gated window's segment has no stretch
/// and runs as long as the window is in front, so it has no such end.
const LONGEST_SEGMENT: i64 = LONGEST_SECS + SAMPLE_SECS;

impl Store {
    /// Deletes every segment that overlaps `[from, to)`, whole, and every mark in it, in one
    /// transaction; how many segments went. `from` and `to` are seconds since 1970. A segment with
    /// no length at `from` is in it, and an empty span holds nothing. A stretch's segment still
    /// open overlaps up to now, a stretch's no further than the longest it can have run; one that
    /// starts after now (a clock since set back) reaches that far past its start. A stretch whose
    /// last mark this delete took is no longer marked; a mark elsewhere leaves every stretch as
    /// it was. Once the delete commits it is not reported as failed: a vacuum or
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
            // The stretches the span's marks were folded onto, read before they go.
            let stretches: Vec<i64> = tx
                .prepare(
                    "SELECT DISTINCT stretch_id FROM screen_marks
                     WHERE at >= ?1 AND at < ?2 AND stretch_id IS NOT NULL",
                )?
                .query_map([from, to], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            gone = tx.execute(
                "DELETE FROM screen_segments WHERE ?1 < ?2 AND started_at < ?2
                 AND (ended_at > ?1 OR started_at >= ?1 OR (ended_at IS NULL
                      AND (?1 < ?4 OR started_at > ?4)
                      AND (stretch_id IS NULL OR started_at + ?3 > ?1)))",
                [from, to, LONGEST_SEGMENT, SystemClock.now().as_second()],
            )?;
            unlink_orphan_marks(tx)?;
            let marks = tx.execute(
                "DELETE FROM screen_marks WHERE at >= ?1 AND at < ?2",
                [from, to],
            )?;
            for stretch in &stretches {
                tx.execute(
                    "UPDATE screen_segments SET marked = 0 WHERE stretch_id = ?1
                     AND NOT EXISTS (SELECT 1 FROM screen_marks WHERE stretch_id = ?1)",
                    [stretch],
                )?;
            }
            Ok(gone + marks)
        })?;
        Ok(gone)
    }

    /// Removes the segments older than `before`, seconds since 1970, and the marks made before
    /// it; how many segments went. A segment counts by its end, or by its start while it is open:
    /// one open that long was left by a daemon that died. A private one counts by its start, as a
    /// gated window left open ends only when the daemon starts again, however late. The capture
    /// job calls it with 90 days ago.
    pub fn expire(&self, before: i64) -> rusqlite::Result<usize> {
        let before = seconds(before)?;
        let mut segments = 0;
        self.deleting(|tx| {
            segments = tx.execute(
                "DELETE FROM screen_segments
                 WHERE CASE WHEN private THEN started_at ELSE COALESCE(ended_at, started_at) END
                       < ?1",
                [before],
            )?;
            unlink_orphan_marks(tx)?;
            let marks = tx.execute("DELETE FROM screen_marks WHERE at < ?1", [before])?;
            Ok(segments + marks)
        })?;
        Ok(segments)
    }

    /// Ends every segment a daemon that died left open at the latest it can have run: the longest
    /// a stretch's segment runs after its start, the next segment's start, or now, whichever comes
    /// first. A gated window's segment has no stretch, so only the next start or now ends it, which
    /// can be days on: a forget of any time between then deletes it. Too early an end would keep
    /// what a forget asked to go, so it errs the other way.
    /// How many. The capture job calls it when it starts, before its first sample.
    pub fn close_left_open(&self) -> rusqlite::Result<usize> {
        self.conn.execute(
            "UPDATE screen_segments AS s SET ended_at = max(s.started_at, min(
                 CASE WHEN s.stretch_id IS NULL THEN ?2 ELSE s.started_at + ?1 END,
                 (SELECT min(t) FROM (SELECT n.started_at AS t FROM screen_segments n
                                      WHERE n.started_at > s.started_at
                                      UNION ALL SELECT ?2))))
             WHERE ended_at IS NULL",
            [LONGEST_SEGMENT, SystemClock.now().as_second()],
        )
    }

    /// Whether a delete's bytes may still be in the file or its WAL.
    pub fn purge_pending(&self) -> rusqlite::Result<bool> {
        self.conn
            .query_row("SELECT EXISTS (SELECT 1 FROM screen_purges)", [], |r| {
                r.get(0)
            })
    }

    /// Runs `delete` in one transaction with a purge row when it removed
    /// anything; then tries every pending purge. Only the delete's own failure is an error.
    fn deleting(
        &self,
        delete: impl FnOnce(&Transaction) -> rusqlite::Result<usize>,
    ) -> rusqlite::Result<()> {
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
        deleted?;
        // The delete holds; a purge that cannot finish stays pending, and `purge_pending` says so.
        let _ = self.retry_pending_purge(|| std::thread::sleep(CHECKPOINT_PAUSE));
        Ok(())
    }

    /// Vacuums the store, then checkpoints the WAL into the file and empties it; when both
    /// finished, the purge rows that were there before are done. A row written meanwhile stays.
    /// `pause` runs between two tries.
    fn retry_pending_purge(&self, pause: impl FnMut()) -> anyhow::Result<()> {
        let upto: i64 =
            self.conn
                .query_row("SELECT COALESCE(max(id), 0) FROM screen_purges", [], |r| {
                    r.get(0)
                })?;
        if upto == 0 || !self.purge(pause)? {
            return Ok(());
        }
        self.conn
            .execute("DELETE FROM screen_purges WHERE id <= ?1", [upto])?;
        Ok(())
    }

    /// Whether the store was vacuumed and its WAL emptied. Another connection holding a lock or
    /// a read makes either busy, not slow: the connection waits for no lock while it tries, and
    /// gets its wait back after.
    fn purge(&self, pause: impl FnMut()) -> anyhow::Result<bool> {
        let wait: i64 = self
            .conn
            .pragma_query_value(None, "busy_timeout", |r| r.get(0))?;
        self.conn.busy_timeout(Duration::ZERO)?;
        let done = self.vacuum_and_empty(pause);
        self.conn.pragma_update(None, "busy_timeout", wait)?;
        done
    }

    /// A writer holding the lock makes the vacuum busy and a reader makes the checkpoint busy;
    /// either is tried again. A vacuum that fails otherwise is an error, and the purge stays; the
    /// WAL is still checkpointed first, so the zeroed cells reach the file and the WAL empties.
    fn vacuum_and_empty(&self, mut pause: impl FnMut()) -> anyhow::Result<bool> {
        let mut vacuumed = false;
        for attempt in 0..=CHECKPOINT_RETRIES {
            if attempt > 0 {
                pause();
            }
            if !vacuumed {
                match self.conn.execute_batch("VACUUM") {
                    Ok(()) => vacuumed = true,
                    Err(e) if e.sqlite_error_code() == Some(ErrorCode::DatabaseBusy) => continue,
                    Err(e) => {
                        let _ = db::wal_emptied(&self.conn, "main");
                        return Err(e.into());
                    }
                }
            }
            if db::wal_emptied(&self.conn, "main")? {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// A mark whose stretch has no segment left keeps no stretch, as its id goes to the next one; the
/// mark stays, as it was not asked for. Run after a delete of segments, in its transaction.
fn unlink_orphan_marks(tx: &rusqlite::Transaction) -> rusqlite::Result<usize> {
    tx.execute(
        "UPDATE screen_marks SET stretch_id = NULL WHERE stretch_id IS NOT NULL
         AND stretch_id NOT IN (SELECT stretch_id FROM screen_segments WHERE stretch_id IS NOT NULL)",
        [],
    )
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::sync::Mutex;

    use brain_platform::dirs::Dirs;
    use zeroize::Zeroizing;

    use super::*;
    use crate::keys::Keys;

    #[derive(Default)]
    struct TestKeys(Mutex<Option<Vec<u8>>>);

    impl Keys for TestKeys {
        fn load(&self) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
            Ok(self.0.lock().unwrap().clone().map(Zeroizing::new))
        }
        fn store(&self, key: &[u8]) -> io::Result<()> {
            *self.0.lock().unwrap() = Some(key.to_vec());
            Ok(())
        }
    }

    fn pending(home: &std::path::Path, keys: &TestKeys) -> Store {
        let store = Store::open(&Dirs::from_home(home), keys).unwrap();
        store
            .conn
            .execute("INSERT INTO screen_purges (requested_at) VALUES (1)", [])
            .unwrap();
        store
    }

    /// A vacuum that fails for a reason other than a lock leaves the purge row, though the
    /// checkpoint would finish: the titles may still be in the file. A vacuum attaches a database
    /// of its own, so a limit of none fails it and nothing else.
    #[test]
    fn a_vacuum_that_fails_leaves_the_purge_row() {
        let home = tempfile::tempdir().unwrap();
        let store = pending(home.path(), &TestKeys::default());
        store
            .conn
            .set_limit(rusqlite::limits::Limit::SQLITE_LIMIT_ATTACHED, 0)
            .unwrap();
        let wal = std::path::PathBuf::from(format!("{}-wal", store.conn.path().unwrap()));
        assert!(std::fs::metadata(&wal).unwrap().len() > 0);
        assert!(store.retry_pending_purge(|| {}).is_err());
        assert!(store.purge_pending().unwrap());
        assert_eq!(std::fs::metadata(&wal).unwrap().len(), 0);
    }

    #[test]
    fn a_delete_leaves_later_writes_synced_in_full() {
        let home = tempfile::tempdir().unwrap();
        // A purge already pending, so the delete runs the vacuum and the checkpoint too.
        let store = pending(home.path(), &TestKeys::default());
        store.delete_range(0, 1).unwrap();
        assert!(!store.purge_pending().unwrap());
        let synchronous: i64 = store
            .conn
            .query_row("PRAGMA synchronous", [], |r| r.get(0))
            .unwrap();
        assert_eq!(synchronous, 2, "FULL");
    }

    fn other_connection(store: &Store, keys: &TestKeys) -> rusqlite::Connection {
        db::open_keyed(
            std::path::Path::new(store.conn.path().unwrap()),
            super::super::MIGRATIONS,
            &keys.load().unwrap().unwrap(),
        )
        .unwrap()
    }

    fn lock_wait(store: &Store) -> i64 {
        store
            .conn
            .pragma_query_value(None, "busy_timeout", |r| r.get(0))
            .unwrap()
    }

    /// A writer holding the lock makes the vacuum busy, and it is tried again. The purge it
    /// asked for meanwhile is not taken for one this try finished.
    #[test]
    fn a_vacuum_a_writer_blocks_is_tried_again() {
        let home = tempfile::tempdir().unwrap();
        let keys = TestKeys::default();
        let store = pending(home.path(), &keys);
        let writer = other_connection(&store, &keys);
        writer
            .execute_batch("BEGIN IMMEDIATE; INSERT INTO screen_purges (requested_at) VALUES (2);")
            .unwrap();
        let mut pauses = 0;
        store
            .retry_pending_purge(|| {
                if pauses == 0 {
                    writer.execute_batch("COMMIT").unwrap();
                }
                pauses += 1;
            })
            .unwrap();
        assert!(pauses > 0);
        let left: Vec<i64> = store
            .conn
            .prepare("SELECT requested_at FROM screen_purges")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(left, [2]);
    }

    /// The tries wait for no lock, and the store's wait is back after them.
    #[test]
    fn a_checkpoint_finishes_when_the_reader_leaves() {
        let home = tempfile::tempdir().unwrap();
        let keys = TestKeys::default();
        let store = pending(home.path(), &keys);
        let wait = lock_wait(&store);
        assert!(wait > 0);
        let reader = other_connection(&store, &keys);
        reader
            .execute_batch("BEGIN; SELECT count(*) FROM screen_purges;")
            .unwrap();
        let mut waits = Vec::new();
        store
            .retry_pending_purge(|| {
                if waits.is_empty() {
                    reader.execute_batch("COMMIT").unwrap();
                }
                waits.push(lock_wait(&store));
            })
            .unwrap();
        assert_eq!(waits.first(), Some(&0));
        assert_eq!(lock_wait(&store), wait);
        assert!(!store.purge_pending().unwrap());
    }
}
