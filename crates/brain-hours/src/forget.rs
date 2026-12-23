//! Time the person took back. A delete takes its range out of every span of weeks still open, in
//! the record and in each daily copy, and keeps the range, so a capture read again places nothing
//! in it. A reviewed week keeps what the person said was right.

use rusqlite::{Connection, params};

use crate::spans::Source;
use crate::store::Hours;

impl Hours {
    /// Takes `start..end` out of every span of weeks still open in the record, whoever placed it:
    /// a span inside goes, one across an edge is cut back to it, and one around the range keeps
    /// both sides, the later under the first free name of its family; one whose deleted part holds
    /// a whole reviewed week keeps all of it, the open weeks beside included. The range up to
    /// `now` is kept in the same change, which nests in a caller's own when it has one, so time
    /// still to come is read as it happens. `forget_in_copies` follows once it has committed.
    pub fn forget_here(&self, start: i64, end: i64, now: i64) -> anyhow::Result<()> {
        self.transaction(|| {
            self.cut(&self.conn, start, end, None)?;
            keep(&self.conn, start, end.min(now))?;
            Ok(())
        })
    }

    /// `forget_here` in each daily copy and archived record, by its own reviewed weeks, keeping
    /// the range in it too; run only once the record's change has committed, so a copy that
    /// cannot be written undoes nothing. A copy made while a week was reviewed keeps that week's
    /// spans, so one brought back after the week was opened again and its time deleted still
    /// holds that time. A record from before the range was kept is cut and keeps no range.
    pub fn forget_in_copies(&self, start: i64, end: i64, now: i64) -> anyhow::Result<()> {
        self.in_every_copy("hour_spans", |copy| {
            let kept = match brain_index::db::has_table(copy, "forgotten")? {
                true => keep(copy, start, end.min(now))?,
                false => 0,
            };
            Ok(kept + self.cut(copy, start, end, None)?)
        })?;
        Ok(())
    }

    /// Cuts `from..to` out of the record in one change, as `forget_here` does, but only out of
    /// spans whose key is one of `keys` and then `:`: what a reading of the segments a delete
    /// ended or took placed again while it ran. It keeps no range. Nothing, and no wait for the
    /// record, without keys or time.
    pub fn forget_keys(&self, keys: &[String], from: i64, to: i64) -> anyhow::Result<()> {
        if keys.is_empty() || from >= to {
            return Ok(());
        }
        self.transaction(|| Ok(self.cut(&self.conn, from, to, Some(keys)).map(|_| ())?))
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

    /// The names a reading writes `parts` of the piece keyed `key` under: each the row of the
    /// piece's family that covers it, as a delete left it, so the reading rewrites that row; a
    /// part no row covers takes the first name no row holds, `key` itself when free.
    pub(crate) fn part_names(
        &self,
        key: &str,
        parts: &[(i64, i64)],
    ) -> anyhow::Result<Vec<String>> {
        let held = family(&self.conn, key)?;
        let mut names: Vec<String> = Vec::new();
        for &(from, to) in parts {
            let covers = held
                .iter()
                .find(|(name, start, end)| *start < to && *end > from && !names.contains(name));
            let name = match covers {
                Some((name, ..)) => name.clone(),
                None => free(key, |name| {
                    names.iter().any(|n| n == name) || held.iter().any(|(k, ..)| k == name)
                }),
            };
            names.push(name);
        }
        Ok(names)
    }

    /// Whether a span is kept under `key`.
    pub(crate) fn has_span(&self, key: &str) -> anyhow::Result<bool> {
        let held = "SELECT EXISTS(SELECT 1 FROM hour_spans WHERE key = ?1)";
        Ok(self.conn.query_row(held, [key], |r| r.get(0))?)
    }

    /// `a..b` without the reviewed weeks at either end of it; none when nothing open is left, or
    /// a reviewed week lies inside what is.
    fn open_part(
        &self,
        conn: &Connection,
        mut a: i64,
        mut b: i64,
    ) -> rusqlite::Result<Option<(i64, i64)>> {
        while a < b && self.locked_in(conn, a, a + 1)? {
            a = self.week_of(self.week_of(a) + 8 * 86_400_000);
        }
        while a < b && self.locked_in(conn, b - 1, b)? {
            b = self.week_of(b - 1);
        }
        Ok((a < b && !self.locked_in(conn, a, b)?).then_some((a, b)))
    }

    /// Cuts `start..end` out of the spans of open weeks in the record or copy at `conn`, of those
    /// whose key is one of `only` and then `:` when it is given.
    fn cut(
        &self,
        conn: &Connection,
        start: i64,
        end: i64,
        only: Option<&[String]>,
    ) -> rusqlite::Result<usize> {
        let rows: Vec<(String, i64, i64)> = conn
            .prepare(
                "SELECT key, start_ms, end_ms FROM hour_spans WHERE end_ms > ?1 AND start_ms < ?2",
            )?
            .query_map([start, end], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        let mut changed = 0;
        let named = |key: &str| {
            only.is_none_or(|keys| {
                keys.iter().any(|k| {
                    key.strip_prefix(k.as_str())
                        .is_some_and(|r| r.starts_with(':'))
                })
            })
        };
        for (key, s, e) in rows.into_iter().filter(|(key, ..)| named(key)) {
            // Only the part of the range in weeks still open, so a span across the edge of a
            // reviewed week loses what lies in the open one.
            let Some((start, end)) = self.open_part(conn, start.max(s), end.min(e))? else {
                continue;
            };
            if s < start && e > end {
                let held = family(conn, &key)?;
                // A row of its family already over the later part alone, as a reading that put a
                // split piece back whole leaves: one row keeps that time, the one the sweep counts,
                // so a reading of it again finds the one row.
                let over = held
                    .iter()
                    .find(|(k, a, b)| *k != key && (start..=end).contains(a) && *b == e);
                match over {
                    Some((other, ..)) if stands(conn, other, &key)? => {}
                    Some((other, ..)) => {
                        conn.execute(
                            "UPDATE hour_spans SET (client_id, project_id, out, app_type, source,
                                 rule, first_client, written_at_ms) = (SELECT client_id,
                                 project_id, out, app_type, source, rule, first_client,
                                 written_at_ms FROM hour_spans WHERE key = ?1)
                             WHERE key = ?2",
                            params![key, other],
                        )?;
                    }
                    // The later part takes the first name of its family no row holds.
                    None => {
                        let later = free(&key, |name| held.iter().any(|(k, ..)| k == name));
                        conn.execute(
                            "INSERT INTO hour_spans(key, start_ms, end_ms, client_id, project_id,
                                 out, app_type, source, rule, first_client, written_at_ms)
                             SELECT ?3, ?2, end_ms, client_id, project_id, out, app_type,
                                 source, rule, first_client, written_at_ms
                             FROM hour_spans WHERE key = ?1",
                            params![key, end, later],
                        )?;
                    }
                }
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

/// Every key that begins with `?1`, found by the key's own index as a range (`;` follows `:`),
/// so a reading looks at the rows of its piece only, not at all of history.
const FAMILY: &str = "SELECT key, start_ms, end_ms FROM hour_spans
     WHERE key >= ?1 AND key < ?1 || ';' ORDER BY start_ms";

/// The rows of the family of the piece keyed `key`, as `cut` names its parts: `key`, then
/// `key:after`, `key:after:after` and on. Each with its start and end.
fn family(conn: &Connection, key: &str) -> rusqlite::Result<Vec<(String, i64, i64)>> {
    let rows: Vec<(String, i64, i64)> = conn
        .prepare(FAMILY)?
        .query_map([key], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    let of = |name: &str| {
        let rest = &name[key.len()..];
        rest.len().is_multiple_of(6) && rest.as_bytes().chunks(6).all(|c| c == b":after")
    };
    Ok(rows.into_iter().filter(|(name, ..)| of(name)).collect())
}

/// Whether the span keyed `a` wins an instant both cover over the one keyed `b`, as the sweep
/// picks: one on a client or out over one on nobody, then the higher source, then the newer.
fn stands(conn: &Connection, a: &str, b: &str) -> rusqlite::Result<bool> {
    let rank = |key: &str| {
        conn.query_row(
            "SELECT out OR client_id IS NOT NULL, source, written_at_ms FROM hour_spans
             WHERE key = ?1",
            [key],
            |r| {
                let source = Source::parse(&r.get::<_, String>(1)?);
                Ok((r.get::<_, bool>(0)?, source, r.get::<_, i64>(2)?))
            },
        )
    };
    Ok(rank(a)? > rank(b)?)
}

/// The first name of the family of `key` that `taken` does not hold.
fn free(key: &str, taken: impl Fn(&str) -> bool) -> String {
    let mut name = key.to_string();
    while taken(&name) {
        name.push_str(":after");
    }
    name
}

/// Keeps `start..end` as time taken back.
fn keep(conn: &Connection, start: i64, end: i64) -> rusqlite::Result<usize> {
    if start >= end {
        return Ok(0);
    }
    conn.execute(
        "INSERT INTO forgotten(start_ms, end_ms) VALUES (?1, ?2)",
        [start, end],
    )
}

#[cfg(test)]
mod tests;
