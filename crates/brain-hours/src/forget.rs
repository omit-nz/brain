//! Time the person took back. A delete takes its range out of every span of weeks still open, in
//! the record and in each daily copy, and keeps the range, so a capture read again places nothing
//! in it. A reviewed week keeps what the person said was right.

use rusqlite::{Connection, params};

use crate::store::Hours;

impl Hours {
    /// Takes `start..end` out of every span of weeks still open, whoever placed it: a span inside
    /// goes, one across an edge is cut back to it, and one around the range keeps both sides, the
    /// later under its key with `:after`. The range is kept in the same change. Then each daily
    /// copy is cut the same way, by its own reviewed weeks, so one brought back holds none of it.
    pub fn forget(&self, start: i64, end: i64) -> anyhow::Result<()> {
        self.transaction(|| {
            self.cut(&self.conn, start, end)?;
            keep(&self.conn, start, end)?;
            Ok(())
        })?;
        self.in_every_copy("hour_spans", |copy| {
            let kept = match brain_index::db::has_table(copy, "forgotten")? {
                true => keep(copy, start, end)?,
                false => 0,
            };
            Ok(kept + self.cut(copy, start, end)?)
        })?;
        Ok(())
    }

    /// The parts of `start..end` the person took back none of, in order.
    pub(crate) fn not_forgotten(&self, start: i64, end: i64) -> anyhow::Result<Vec<(i64, i64)>> {
        let mut stmt = self.conn.prepare(
            "SELECT start_ms, end_ms FROM forgotten WHERE end_ms > ?1 AND start_ms < ?2
             ORDER BY start_ms",
        )?;
        let gone = stmt.query_map([start, end], |r| Ok((r.get::<_, i64>(0)?, r.get(1)?)))?;
        let (mut parts, mut from) = (Vec::new(), start);
        for range in gone {
            let (gone_start, gone_end) = range?;
            if gone_start > from {
                parts.push((from, gone_start));
            }
            from = from.max(gone_end);
        }
        if from < end {
            parts.push((from, end));
        }
        Ok(parts)
    }

    /// Whether a span is kept under `key`.
    pub(crate) fn has_span(&self, key: &str) -> anyhow::Result<bool> {
        let held = "SELECT EXISTS(SELECT 1 FROM hour_spans WHERE key = ?1)";
        Ok(self.conn.query_row(held, [key], |r| r.get(0))?)
    }

    /// Cuts `start..end` out of the spans of open weeks in the record or copy at `conn`.
    fn cut(&self, conn: &Connection, start: i64, end: i64) -> rusqlite::Result<usize> {
        let rows: Vec<(String, i64, i64)> = conn
            .prepare(
                "SELECT key, start_ms, end_ms FROM hour_spans WHERE end_ms > ?1 AND start_ms < ?2",
            )?
            .query_map([start, end], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        let mut changed = 0;
        for (key, s, e) in rows {
            if self.locked_in(conn, s, e)? {
                continue;
            }
            if s < start && e > end {
                conn.execute(
                    "INSERT OR REPLACE INTO hour_spans(key, start_ms, end_ms, client_id, project_id,
                         out, app_type, source, rule, first_client, written_at_ms)
                     SELECT key || ':after', ?2, end_ms, client_id, project_id, out, app_type,
                         source, rule, first_client, written_at_ms
                     FROM hour_spans WHERE key = ?1",
                    params![key, end],
                )?;
            }
            changed += if s >= start && e <= end {
                conn.execute("DELETE FROM hour_spans WHERE key = ?1", [&key])?
            } else if s < start {
                conn.execute(
                    "UPDATE hour_spans SET end_ms = ?2 WHERE key = ?1",
                    params![key, start],
                )?
            } else {
                conn.execute(
                    "UPDATE hour_spans SET start_ms = ?2 WHERE key = ?1",
                    params![key, end],
                )?
            };
        }
        Ok(changed)
    }
}

/// Keeps `start..end` as time taken back.
fn keep(conn: &Connection, start: i64, end: i64) -> rusqlite::Result<usize> {
    conn.execute(
        "INSERT INTO forgotten(start_ms, end_ms) VALUES (?1, ?2)",
        [start, end],
    )
}
