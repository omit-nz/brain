//! The stuck work tables: items, their moves, names and ties, the needs they read, the waits
//! limits are learned from, and the stalls raised. `brain-index` cannot name the `brain`
//! library's types, so rows hold plain columns: reasons, moves and `next` as their names.

use jiff::{SignedDuration, Timestamp};
use rusqlite::types::Type;
use rusqlite::{OptionalExtension, Row, Transaction, TransactionBehavior, params};

use super::Activity;

#[derive(Debug, Clone, PartialEq)]
pub struct WorkRow {
    pub key: String,
    pub source: String,
    pub open: bool,
    pub owner: Option<String>,
    /// `owner`, `person`, `anyone` or `party:<name>`.
    pub next: String,
    pub by: Option<Timestamp>,
    pub progress: Option<Timestamp>,
    pub why: Option<String>,
    pub no_ai: bool,
    pub first_seen: Timestamp,
    pub last_event: Option<String>,
    pub last_event_at: Option<Timestamp>,
    pub anchor: String,
    pub stuck_at: Option<Timestamp>,
    /// Each move kind and its latest time, by kind.
    pub moves: Vec<(String, Timestamp)>,
    pub names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NeedRow {
    pub key: String,
    pub status: String,
    pub closed_by: Option<String>,
    pub closed_at: Option<Timestamp>,
    pub said: Option<Timestamp>,
    pub review_start: Timestamp,
    /// The need's title and body, where the names it ties by are found.
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tie {
    pub key: String,
    pub other: String,
    /// `replaces` or `need`.
    pub kind: String,
    /// The name a need tie was made by, else empty.
    pub name: String,
    pub at: Timestamp,
}

pub struct NewStuck {
    pub at: Timestamp,
    pub anchor: String,
    pub reason: String,
    pub holds: Vec<(String, String, Timestamp)>,
    pub raised_to: String,
    pub action: String,
    pub limit: SignedDuration,
    pub waited: SignedDuration,
}

/// A stall's top reason and what follows from it.
#[derive(Debug, Clone, PartialEq)]
pub struct Top {
    pub reason: String,
    pub raised_to: String,
    pub action: String,
    pub limit: SignedDuration,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stuck {
    pub id: i64,
    pub at: Timestamp,
    pub anchor: String,
    pub reason: String,
    /// Every `(reason, key, start)` the stall holds, `start` being the row's start when it was
    /// raised or joined: a row whose start has moved since is a new wait, not this one.
    pub holds: Vec<(String, String, Timestamp)>,
    pub raised_to: String,
    pub action: String,
    pub limit: SignedDuration,
    pub waited: SignedDuration,
    pub posting: Option<String>,
    pub posted: Option<Timestamp>,
    pub recheck_at: Option<Timestamp>,
    pub rechecks: i64,
    pub cleared: Option<Timestamp>,
    pub cleared_by: Option<String>,
    /// When a live session was told of it on a turn.
    pub shown: Option<Timestamp>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewCase {
    pub at: Timestamp,
    pub from: String,
    pub kind: String,
    pub anchor: String,
    pub keys: String,
    pub events: String,
    pub expected: String,
}

fn ms(t: Timestamp) -> i64 {
    t.as_millisecond()
}

fn time(r: &Row, i: usize) -> rusqlite::Result<Timestamp> {
    Timestamp::from_millisecond(r.get(i)?)
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(i, Type::Integer, Box::new(e)))
}

fn maybe_time(r: &Row, i: usize) -> rusqlite::Result<Option<Timestamp>> {
    match r.get::<_, Option<i64>>(i)? {
        None => Ok(None),
        Some(_) => time(r, i).map(Some),
    }
}

const WORK: &str = "SELECT key, source, open, owner, next, by, progress, why, no_ai, first_seen,
                           last_event, last_event_at, anchor, stuck_at FROM work";

const STUCK: &str = "SELECT id, at, anchor, reason, holds, raised_to, action, \"limit\", waited,
                            posting, posted, recheck_at, rechecks, cleared, cleared_by, shown FROM stuck";

const NEEDS: &str = "SELECT key, status, closed_by, closed_at, said, review_start, text FROM needs";
/// The rows `due_work` reads: the `work_due` index serves only a clause that implies its `WHERE`.
const DUE: &str = "open = 1 AND stuck_at IS NOT NULL AND stuck_at <= ?1 ORDER BY stuck_at, key";

impl Activity {
    /// Runs `f` in one immediate transaction: all of it is written, or none.
    pub fn transaction<T>(
        &self,
        f: impl FnOnce(&Activity) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let out = f(self)?;
        tx.commit()?;
        Ok(out)
    }

    /// Writes an item, its moves and its names, replacing what was kept for its key.
    pub fn put_work(&self, w: &WorkRow) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO work(key, source, open, owner, next, by, progress, why, no_ai,
                                         first_seen, last_event, last_event_at, anchor, stuck_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                w.key,
                w.source,
                w.open,
                w.owner,
                w.next,
                w.by.map(ms),
                w.progress.map(ms),
                w.why,
                w.no_ai,
                ms(w.first_seen),
                w.last_event,
                w.last_event_at.map(ms),
                w.anchor,
                w.stuck_at.map(ms),
            ],
        )?;
        self.conn
            .execute("DELETE FROM moves WHERE key = ?1", [&w.key])?;
        for (kind, at) in &w.moves {
            self.conn.execute(
                "INSERT INTO moves(key, kind, at) VALUES (?1, ?2, ?3)",
                params![w.key, kind, ms(*at)],
            )?;
        }
        self.conn
            .execute("DELETE FROM names WHERE key = ?1", [&w.key])?;
        for name in &w.names {
            self.conn.execute(
                "INSERT OR IGNORE INTO names(name, key) VALUES (?1, ?2)",
                params![name, w.key],
            )?;
        }
        Ok(())
    }

    pub fn work(&self, key: &str) -> anyhow::Result<Option<WorkRow>> {
        Ok(self.work_where("key = ?1", [key])?.pop())
    }

    /// Every item whose anchor is `anchor`, by key.
    pub fn piece(&self, anchor: &str) -> anyhow::Result<Vec<WorkRow>> {
        self.work_where("anchor = ?1 ORDER BY key", [anchor])
    }

    /// The open items `owner` owns, by key.
    pub fn owned_by(&self, owner: &str) -> anyhow::Result<Vec<WorkRow>> {
        self.work_where("open = 1 AND owner = ?1 ORDER BY key", [owner])
    }

    /// The open items whose `stuck_at` is at or before `now`, earliest first.
    pub fn due_work(&self, now: Timestamp) -> anyhow::Result<Vec<WorkRow>> {
        self.work_where(DUE, [ms(now)])
    }

    pub fn earliest_stuck_at(&self) -> anyhow::Result<Option<Timestamp>> {
        let at: Option<i64> = self.conn.query_row(
            "SELECT min(stuck_at) FROM work WHERE open = 1 AND stuck_at IS NOT NULL",
            [],
            |r| r.get(0),
        )?;
        Ok(at.map(Timestamp::from_millisecond).transpose()?)
    }

    /// Each name of an open item, with its key.
    pub fn open_names(&self) -> anyhow::Result<Vec<(String, String)>> {
        let mut st = self.conn.prepare(
            "SELECT n.name, n.key FROM names n JOIN work w ON w.key = n.key
             WHERE w.open = 1 ORDER BY n.name, n.key",
        )?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The posting time of the newest room post taken.
    pub fn posts_taken_at(&self) -> anyhow::Result<Option<Timestamp>> {
        let at: Option<i64> = self
            .conn
            .query_row("SELECT max(at) FROM posts_taken", [], |r| r.get(0))?;
        Ok(at.map(Timestamp::from_millisecond).transpose()?)
    }

    /// Records posts taken up to `at`; an older time moves nothing back. Post ids from before
    /// the mark's second go, as the start scan never reads them again.
    pub fn take_posts_until(&self, at: Timestamp) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT INTO posts_taken (id, at) VALUES (1, ?1)
             ON CONFLICT (id) DO UPDATE SET at = max(at, excluded.at)",
            params![ms(at)],
        )?;
        self.conn.execute(
            "DELETE FROM post_ids WHERE at < (SELECT at - at % 1000 FROM posts_taken)",
            [],
        )?;
        Ok(())
    }

    /// Records post `id`, written at `at`, as taken: false when it was taken before.
    pub fn take_post(&self, id: &str, at: Timestamp) -> anyhow::Result<bool> {
        let n = self.conn.execute(
            "INSERT OR IGNORE INTO post_ids (id, at) VALUES (?1, ?2)",
            params![id, ms(at)],
        )?;
        Ok(n == 1)
    }

    /// Closes an item by the event `by`, and takes it out of every tick.
    pub fn close_work(&self, key: &str, at: Timestamp, by: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE work SET open = 0, last_event = ?2, last_event_at = ?3, stuck_at = NULL
             WHERE key = ?1",
            params![key, by, ms(at)],
        )?;
        Ok(())
    }

    pub fn put_need(&self, n: &NeedRow) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO needs(key, status, closed_by, closed_at, said, review_start,
                                          text)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                n.key,
                n.status,
                n.closed_by,
                n.closed_at.map(ms),
                n.said.map(ms),
                ms(n.review_start),
                n.text
            ],
        )?;
        Ok(())
    }

    pub fn need(&self, key: &str) -> anyhow::Result<Option<NeedRow>> {
        Ok(self.needs_where("key = ?1", [key])?.pop())
    }

    pub fn drop_need(&self, key: &str) -> anyhow::Result<()> {
        self.conn
            .execute("DELETE FROM needs WHERE key = ?1", [key])?;
        Ok(())
    }

    /// The open needs, and the closed ones with a close day, whose text holds `name` in any case. The caller keeps those that name it
    /// at word edges.
    pub fn needs_naming(&self, name: &str) -> anyhow::Result<Vec<NeedRow>> {
        // SQLite's lower() folds ASCII only; a name is matched in any case, Unicode included.
        let name = name.to_lowercase();
        let mut needs =
            self.needs_where("status = 'open' OR closed_at IS NOT NULL ORDER BY key", [])?;
        needs.retain(|n| n.text.to_lowercase().contains(&name));
        Ok(needs)
    }

    pub fn tie(&self, t: &Tie) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO ties(key, other, kind, name, at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![t.key, t.other, t.kind, t.name, ms(t.at)],
        )?;
        Ok(())
    }

    /// Drops the ties of `kind` that `key` made.
    pub fn untie(&self, key: &str, kind: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "DELETE FROM ties WHERE key = ?1 AND kind = ?2",
            params![key, kind],
        )?;
        Ok(())
    }

    /// Every tie `key` made or is the other end of.
    pub fn ties_of(&self, key: &str) -> anyhow::Result<Vec<Tie>> {
        let mut st = self.conn.prepare(
            "SELECT key, other, kind, name, at FROM ties WHERE key = ?1 OR other = ?1
             ORDER BY key, other, kind",
        )?;
        let rows = st.query_map([key], |r| {
            Ok(Tie {
                key: r.get(0)?,
                other: r.get(1)?,
                kind: r.get(2)?,
                name: r.get(3)?,
                at: time(r, 4)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Keeps how long `rule`'s expected event took for `item`, once per event: false when this
    /// event was kept already.
    pub fn add_wait(
        &self,
        rule: &str,
        source: &str,
        item: &str,
        event: &str,
        waited: SignedDuration,
        at: Timestamp,
    ) -> anyhow::Result<bool> {
        let n = self.conn.execute(
            "INSERT OR IGNORE INTO waits(rule, source, item, event, waited, at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![rule, source, item, event, waited.as_millis() as i64, ms(at)],
        )?;
        Ok(n > 0)
    }

    /// The newest `n` waits kept for `rule` and `source`, newest first.
    pub fn waits(&self, rule: &str, source: &str, n: usize) -> anyhow::Result<Vec<SignedDuration>> {
        let mut st = self.conn.prepare(
            "SELECT waited FROM waits WHERE rule = ?1 AND source = ?2
             ORDER BY at DESC, id DESC LIMIT ?3",
        )?;
        let rows = st.query_map(params![rule, source, n as i64], |r| {
            Ok(SignedDuration::from_millis(r.get(0)?))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Raises a stall: `None` when its anchor has an open one already.
    pub fn raise(&self, s: &NewStuck) -> anyhow::Result<Option<i64>> {
        let n = self.conn.execute(
            "INSERT OR IGNORE INTO stuck(at, anchor, reason, holds, raised_to, action, \"limit\",
                                         waited)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                ms(s.at),
                s.anchor,
                s.reason,
                serde_json::to_string(&s.holds)?,
                s.raised_to,
                s.action,
                s.limit.as_millis() as i64,
                s.waited.as_millis() as i64,
            ],
        )?;
        Ok((n > 0).then(|| self.conn.last_insert_rowid()))
    }

    /// A stall's holds and its top reason, written with that reason's target, action and
    /// limit, so none of them is left from a reason the stall no longer has.
    pub fn set_holds(
        &self,
        id: i64,
        top: &Top,
        holds: &[(String, String, Timestamp)],
    ) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE stuck SET reason = ?2, raised_to = ?3, action = ?4, \"limit\" = ?5, holds = ?6
             WHERE id = ?1",
            params![
                id,
                top.reason,
                top.raised_to,
                top.action,
                top.limit.as_millis() as i64,
                serde_json::to_string(holds)?
            ],
        )?;
        Ok(())
    }

    /// Every open stall, oldest first.
    pub fn open_stuck(&self) -> anyhow::Result<Vec<Stuck>> {
        let mut st = self
            .conn
            .prepare(&format!("{STUCK} WHERE cleared IS NULL ORDER BY at, id"))?;
        let rows = st.query_map([], |r| {
            let holds: String = r.get(4)?;
            Ok(Stuck {
                id: r.get(0)?,
                at: time(r, 1)?,
                anchor: r.get(2)?,
                reason: r.get(3)?,
                holds: serde_json::from_str(&holds).map_err(|e| {
                    rusqlite::Error::FromSqlConversionFailure(4, Type::Text, Box::new(e))
                })?,
                raised_to: r.get(5)?,
                action: r.get(6)?,
                limit: SignedDuration::from_millis(r.get(7)?),
                waited: SignedDuration::from_millis(r.get(8)?),
                posting: r.get(9)?,
                posted: maybe_time(r, 10)?,
                recheck_at: maybe_time(r, 11)?,
                rechecks: r.get(12)?,
                cleared: maybe_time(r, 13)?,
                cleared_by: r.get(14)?,
                shown: maybe_time(r, 15)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn clear_stuck(&self, id: i64, at: Timestamp, by: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE stuck SET cleared = ?2, cleared_by = ?3 WHERE id = ?1 AND cleared IS NULL",
            params![id, ms(at), by],
        )?;
        Ok(())
    }

    /// Moves the open stall of anchor `from` to anchor `to`.
    pub fn rekey_stuck(&self, from: &str, to: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE stuck SET anchor = ?2 WHERE anchor = ?1 AND cleared IS NULL",
            params![from, to],
        )?;
        Ok(())
    }

    /// When a stall's held read is looked at again, and how many times it has been.
    pub fn set_recheck(&self, id: i64, at: Option<Timestamp>, rechecks: i64) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE stuck SET recheck_at = ?2, rechecks = ?3 WHERE id = ?1",
            params![id, at.map(ms), rechecks],
        )?;
        Ok(())
    }

    /// Kept before a stall's post is written, so a later tick knows where to look for it, and
    /// cleared when the write fails.
    pub fn mark_stuck_posting(&self, id: i64, room: Option<&str>) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE stuck SET posting = ?2 WHERE id = ?1",
            params![id, room],
        )?;
        Ok(())
    }

    pub fn mark_stuck_posted(&self, id: i64, at: Timestamp) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE stuck SET posted = ?2 WHERE id = ?1 AND posted IS NULL",
            params![id, ms(at)],
        )?;
        Ok(())
    }

    /// Marks each open stall in `ids` that was not yet said as said at `at`, and returns the ones
    /// it marked: of two sessions marking the same stall, one gets it back.
    pub fn mark_stuck_shown(&self, ids: &[i64], at: Timestamp) -> anyhow::Result<Vec<i64>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        // One transaction: all of them marked or none, so a stall is never marked and unsaid.
        self.transaction(|act| {
            let mut marked = Vec::new();
            for id in ids {
                let n = act.conn.execute(
                    "UPDATE stuck SET shown = ?2 WHERE id = ?1 AND shown IS NULL AND cleared IS NULL",
                    params![id, ms(at)],
                )?;
                if n == 1 {
                    marked.push(*id);
                }
            }
            Ok(marked)
        })
    }

    pub fn add_case(&self, c: &NewCase) -> anyhow::Result<i64> {
        self.conn.execute(
            "INSERT INTO cases(at, \"from\", kind, anchor, keys, events, expected)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                ms(c.at),
                c.from,
                c.kind,
                c.anchor,
                c.keys,
                c.events,
                c.expected
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn case(&self, id: i64) -> anyhow::Result<Option<NewCase>> {
        Ok(self
            .conn
            .query_row(
                "SELECT at, \"from\", kind, anchor, keys, events, expected FROM cases WHERE id = ?1",
                [id],
                |r| {
                    Ok(NewCase {
                        at: time(r, 0)?,
                        from: r.get(1)?,
                        kind: r.get(2)?,
                        anchor: r.get(3)?,
                        keys: r.get(4)?,
                        events: r.get(5)?,
                        expected: r.get(6)?,
                    })
                },
            )
            .optional()?)
    }

    fn work_where(&self, only: &str, args: impl rusqlite::Params) -> anyhow::Result<Vec<WorkRow>> {
        let mut st = self.conn.prepare(&format!("{WORK} WHERE {only}"))?;
        let rows = st.query_map(args, |r| {
            Ok(WorkRow {
                key: r.get(0)?,
                source: r.get(1)?,
                open: r.get(2)?,
                owner: r.get(3)?,
                next: r.get(4)?,
                by: maybe_time(r, 5)?,
                progress: maybe_time(r, 6)?,
                why: r.get(7)?,
                no_ai: r.get(8)?,
                first_seen: time(r, 9)?,
                last_event: r.get(10)?,
                last_event_at: maybe_time(r, 11)?,
                anchor: r.get(12)?,
                stuck_at: maybe_time(r, 13)?,
                moves: Vec::new(),
                names: Vec::new(),
            })
        })?;
        let mut out: Vec<WorkRow> = rows.collect::<Result<_, _>>()?;
        let mut moves = self
            .conn
            .prepare("SELECT kind, at FROM moves WHERE key = ?1 ORDER BY kind")?;
        let mut names = self
            .conn
            .prepare("SELECT name FROM names WHERE key = ?1 ORDER BY rowid")?;
        for w in &mut out {
            w.moves = moves
                .query_map([&w.key], |r| Ok((r.get(0)?, time(r, 1)?)))?
                .collect::<Result<_, _>>()?;
            w.names = names
                .query_map([&w.key], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
        }
        Ok(out)
    }

    fn needs_where(&self, only: &str, args: impl rusqlite::Params) -> anyhow::Result<Vec<NeedRow>> {
        let mut st = self.conn.prepare(&format!("{NEEDS} WHERE {only}"))?;
        let rows = st.query_map(args, |r| {
            Ok(NeedRow {
                key: r.get(0)?,
                status: r.get(1)?,
                closed_by: r.get(2)?,
                closed_at: maybe_time(r, 3)?,
                said: maybe_time(r, 4)?,
                review_start: time(r, 5)?,
                text: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn due_work_reads_only_rows_past_stuck_at() {
        let dir = tempfile::tempdir().unwrap();
        let a = Activity::open(&dir.path().join(crate::files::ACTIVITY)).unwrap();
        let t0: Timestamp = "2026-12-01T00:00:00Z".parse().unwrap();
        let h = SignedDuration::from_hours;
        a.transaction(|a| {
            for i in 0..10_000 {
                let stuck_at = if i % 1000 == 0 && i < 3000 {
                    t0
                } else {
                    t0 + h(100)
                };
                a.put_work(&WorkRow {
                    key: format!("k{i:05}"),
                    source: "brain".into(),
                    open: true,
                    owner: None,
                    next: "owner".into(),
                    by: None,
                    progress: None,
                    why: None,
                    no_ai: false,
                    first_seen: t0,
                    last_event: None,
                    last_event_at: None,
                    anchor: format!("k{i:05}"),
                    stuck_at: Some(stuck_at),
                    moves: Vec::new(),
                    names: Vec::new(),
                })?;
            }
            Ok(())
        })
        .unwrap();
        let keys: Vec<String> = a
            .due_work(t0 + h(1))
            .unwrap()
            .into_iter()
            .map(|w| w.key)
            .collect();
        assert_eq!(keys, ["k00000", "k01000", "k02000"]);
        let plan: Vec<String> = a
            .conn
            .prepare(&format!("EXPLAIN QUERY PLAN {WORK} WHERE {DUE}"))
            .unwrap()
            .query_map([1i64], |r| r.get::<_, String>(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(plan.iter().any(|p| p.contains("work_due")), "{plan:?}");
    }
}
