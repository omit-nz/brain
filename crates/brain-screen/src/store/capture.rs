//! What the capture job reads and writes beyond a segment's open and close: the count of changes a
//! sample must see, the stretch a new segment joins, and the marks it folds onto stretches.

use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};

use super::Store;

/// The setting that holds since when the job has waited on a probe that does not answer.
const WAITING: &str = "probe_waiting";

impl Store {
    /// A write transaction, for the job's sample: everything inside it sees the same store.
    pub(crate) fn begin(&self) -> rusqlite::Result<Transaction<'_>> {
        Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)
    }

    /// The count of pauses, resumes, turns on or off and deletes so far.
    pub(crate) fn changes(&self) -> rusqlite::Result<i64> {
        self.conn
            .query_row("SELECT n FROM screen_version", [], |r| r.get(0))
    }

    pub(crate) fn has_segment(&self, id: i64) -> rusqlite::Result<bool> {
        self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM screen_segments WHERE id = ?1)",
            [id],
            |r| r.get(0),
        )
    }

    /// An id no stretch in the store has.
    pub(crate) fn next_stretch(&self) -> i64 {
        self.conn
            .query_row(
                "SELECT COALESCE(max(stretch_id), 0) + 1 FROM screen_segments",
                [],
                |r| r.get(0),
            )
            .unwrap_or(1)
    }

    /// Marks segment `id` when a mark already fell on its stretch.
    pub(crate) fn carry_mark(&self, id: i64, stretch: Option<i64>) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE screen_segments SET marked = 1 WHERE id = ?1
             AND EXISTS (SELECT 1 FROM screen_segments WHERE stretch_id = ?2 AND marked = 1)",
            params![id, stretch],
        )?;
        Ok(())
    }

    /// Puts each mark up to `now` not yet folded on the stretch its time falls in, or on nothing
    /// when a gated window or no window was in front then.
    pub(crate) fn fold_marks(&self, now: i64) -> rusqlite::Result<()> {
        let marks = self
            .conn
            .prepare("SELECT id, at FROM screen_marks WHERE outcome IS NULL AND at <= ?1")?
            .query_map([now], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (mark, at) in marks {
            let stretch: Option<Option<i64>> = self
                .conn
                .query_row(
                    "SELECT CASE WHEN private THEN NULL ELSE stretch_id END FROM screen_segments
                     WHERE started_at <= ?1 AND COALESCE(ended_at, ?2) >= ?1
                     ORDER BY started_at DESC, id DESC LIMIT 1",
                    [at, now],
                    |r| r.get(0),
                )
                .optional()?;
            let outcome = match stretch.flatten() {
                Some(id) => {
                    self.conn.execute(
                        "UPDATE screen_segments SET marked = 1 WHERE stretch_id = ?1",
                        [id],
                    )?;
                    "marked"
                }
                None => "gated",
            };
            self.conn.execute(
                "UPDATE screen_marks SET outcome = ?2 WHERE id = ?1",
                params![mark, outcome],
            )?;
        }
        Ok(())
    }

    /// How many marks fell on a gated window since the tray was last told, and from now told.
    pub fn take_gated_marks(&self) -> rusqlite::Result<usize> {
        self.conn.execute(
            "UPDATE screen_marks SET told = 1 WHERE outcome = 'gated' AND told = 0",
            [],
        )
    }

    /// The times of the marks within `[from, to)` that carry no tag, oldest first; a mark on a
    /// gated window marked nothing and is left out.
    pub fn untagged_marks(&self, from: i64, to: i64) -> rusqlite::Result<Vec<i64>> {
        self.conn
            .prepare(
                "SELECT at FROM screen_marks
                 WHERE at >= ?1 AND at < ?2 AND (tag IS NULL OR tag = '')
                   AND outcome IS NOT 'gated'
                 ORDER BY at",
            )?
            .query_map([from, to], |r| r.get(0))?
            .collect()
    }

    /// Since when the job has waited on a probe that does not answer, if it does.
    pub fn waiting_since(&self) -> rusqlite::Result<Option<i64>> {
        Ok(self.setting(WAITING)?.and_then(|v| v.parse().ok()))
    }

    /// Says the job waits on its probe from `since`, or with `None` that it does not.
    pub fn set_waiting(&self, since: Option<i64>) -> rusqlite::Result<()> {
        self.set_setting(WAITING, &since.map(|t| t.to_string()).unwrap_or_default())
    }

    /// The store's own connection, for the tests of crates that may not name its file.
    #[cfg(feature = "testing")]
    pub fn conn(&self) -> &rusqlite::Connection {
        &self.conn
    }
}
