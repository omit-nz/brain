//! The activity namespace of `brain.db`: counts of what brain did, per day, kind and door, and
//! the gaps (questions no note answered). It is not a cache of the vault, so it is kept when the
//! index is rebuilt. Counts hold names and numbers only; a gap's question stays
//! in `gaps`, which no report reads.

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use anyhow::ensure;
use brain_report::{Door, Event};
use jiff::Timestamp;
use jiff::civil::Date;
use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use crate::{db, files};

/// The activity steps of brain 0.9.0's own file, frozen as that release shipped them.
pub const LEGACY_ACTIVITY_MIGRATIONS: &db::Migrations = &db::Migrations {
    namespace: "activity",
    steps: &[
        (
            "0001_activity",
            include_str!("../migrations/activity/0001_activity.sql"),
        ),
        (
            "0002_sends",
            include_str!("../migrations/activity/0002_sends.sql"),
        ),
        (
            "0003_misses",
            include_str!("../migrations/activity/0003_misses.sql"),
        ),
        (
            "0004_one_gap_a_question",
            include_str!("../migrations/activity/0004_one_gap_a_question.sql"),
        ),
        (
            "0005_slips",
            include_str!("../migrations/activity/0005_slips.sql"),
        ),
    ],
};

/// The activity namespace of `files::BRAIN`.
pub const BRAIN_ACTIVITY_MIGRATIONS: &db::Migrations = &db::Migrations {
    namespace: "activity",
    steps: &[
        (
            "0001_activity_truth",
            include_str!("../migrations/brain_activity/0001_activity_truth.sql"),
        ),
        (
            "0002_send_states",
            include_str!("../migrations/brain_activity/0002_send_states.sql"),
        ),
        (
            "0003_slip_states",
            include_str!("../migrations/brain_activity/0003_slip_states.sql"),
        ),
    ],
};

/// Reads `state` from the outcome each day kept before there were states.
const FILL_SEND_STATES: &str = "UPDATE activity_sends SET state = CASE
    WHEN outcome = 'sent' THEN 'sent'
    WHEN outcome GLOB 'refused*' THEN 'refused'
    WHEN outcome GLOB 'failed*' THEN 'failed'
    ELSE 'pending' END;";

/// Reads `state` from the columns each slip kept before there were states.
const FILL_SLIP_STATES: &str = "UPDATE slips SET state = CASE
    WHEN posted IS NOT NULL THEN 'posted'
    WHEN posting IS NOT NULL THEN 'posting'
    WHEN kind <> 'unshown' THEN 'kept'
    ELSE 'pending' END;";

/// Every statement of the steps after the first that writes rows, word for word and in order. A
/// test holds the steps to this list.
const FILLS: &[&str] = &[FILL_SEND_STATES, FILL_SLIP_STATES];

/// Runs `FILLS` again, on rows a fold has just brought in from a release that had none of those
/// steps: the steps themselves ran before the rows were there.
pub(crate) fn backfill(conn: &Connection) -> rusqlite::Result<()> {
    for fill in FILLS {
        conn.execute(fill, [])?;
    }
    Ok(())
}

pub struct Activity {
    conn: Connection,
}

/// A question no note answered.
#[derive(Debug, Clone, PartialEq)]
pub struct Gap {
    pub id: i64,
    pub at: Timestamp,
    pub door: Door,
    pub query: String,
    pub area: Option<String>,
}

/// What a session said brain missed, as it said it.
#[derive(Debug, Clone, PartialEq)]
pub struct Miss {
    pub id: i64,
    pub at: Timestamp,
    pub door: Door,
    pub kind: String,
    pub query: String,
    pub expected: String,
    pub truth: String,
    pub source: String,
    pub shown: Option<String>,
}

/// A miss as it is reported.
pub struct Reported<'a> {
    pub kind: &'a str,
    pub query: &'a str,
    pub expected: &'a str,
    pub truth: &'a str,
    pub source: &'a str,
    pub shown: Option<&'a str>,
}

/// An ask that slipped, as it is raised: who asked whom, in which post, and when.
pub struct NewSlip<'a> {
    /// `daemon`, or the door of the session that reported it.
    pub source: &'a str,
    /// `unshown`, `unanswered` or `reported`.
    pub kind: &'a str,
    /// The ask's post id.
    pub ask: &'a str,
    pub room: &'a str,
    pub asker: &'a str,
    pub owes: &'a str,
    pub asked_at: Timestamp,
    pub title: &'a str,
    pub rel: &'a str,
    pub what: Option<&'a str>,
}

/// Where a slip stands. `Posted` and `Kept` are final.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlipState {
    Pending,
    /// Its post is being written to the room `posting` names.
    Posting,
    Posted,
    /// Never posted, by its kind.
    Kept,
}

impl SlipState {
    const ALL: [SlipState; 4] = [
        SlipState::Pending,
        SlipState::Posting,
        SlipState::Posted,
        SlipState::Kept,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            SlipState::Pending => "pending",
            SlipState::Posting => "posting",
            SlipState::Posted => "posted",
            SlipState::Kept => "kept",
        }
    }

    /// The transition table: the states a slip may come to this one from.
    fn comes_from(self) -> &'static [&'static str] {
        match self {
            SlipState::Pending | SlipState::Posted => &["posting"],
            SlipState::Posting => &["pending"],
            SlipState::Kept => &[],
        }
    }
}

/// A slip as kept, and when it was posted, if it was.
#[derive(Debug, Clone, PartialEq)]
pub struct Slip {
    pub id: i64,
    pub at: Timestamp,
    pub source: String,
    pub kind: String,
    pub ask: String,
    pub room: String,
    pub asker: String,
    pub owes: String,
    pub asked_at: Timestamp,
    pub title: String,
    pub rel: String,
    pub what: Option<String>,
    pub state: SlipState,
    /// The room its post is being written to. That it is set does not mean the state is
    /// `Posting`: a slip posted before migration `0003_slip_states` still holds its room here.
    pub posting: Option<String>,
    pub posted: Option<Timestamp>,
}

/// Where a day's report stands. `Sent` and `Refused` are final.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendState {
    Pending,
    Sent,
    Refused,
    Failed,
}

impl SendState {
    const ALL: [SendState; 4] = [
        SendState::Pending,
        SendState::Sent,
        SendState::Refused,
        SendState::Failed,
    ];

    fn as_str(self) -> &'static str {
        match self {
            SendState::Pending => "pending",
            SendState::Sent => "sent",
            SendState::Refused => "refused",
            SendState::Failed => "failed",
        }
    }

    /// The transition table: the states a day may come to this one from.
    fn comes_from(self) -> &'static [&'static str] {
        match self {
            SendState::Sent | SendState::Refused | SendState::Failed => &["pending", "failed"],
            SendState::Pending => &[],
        }
    }
}

/// `'a', 'b'`: the states an UPDATE may leave, as its `IN` names them.
fn quoted(states: &[&str]) -> String {
    let quoted: Vec<String> = states.iter().map(|s| format!("'{s}'")).collect();
    quoted.join(", ")
}

/// The error of a row of `table` whose state, read at `index`, is none brain knows.
fn unknown_state(index: usize, table: &str, state: &str) -> rusqlite::Error {
    let why = format!("{table}.state holds {state:?}, which is no state brain knows");
    rusqlite::Error::FromSqlConversionFailure(index, Type::Text, why.into())
}

/// A day's report as ledgered: the bytes sent, their signature and what came of sending them.
#[derive(Debug, Clone, PartialEq)]
pub struct Send {
    pub day: Date,
    pub at: Timestamp,
    pub body: Vec<u8>,
    pub signature: String,
    pub state: SendState,
    /// The state in more words: `failed: 503`.
    pub outcome: String,
}

impl Activity {
    /// The activity of the data folder `data`, never made here: until a writer has made the
    /// store, `store::Updating`.
    pub fn open(data: &Path) -> anyhow::Result<Activity> {
        Ok(Activity {
            conn: db::open_made(
                data,
                files::BRAIN,
                BRAIN_ACTIVITY_MIGRATIONS,
                db::Durability::Normal,
                Duration::from_millis(db::BUSY_MS),
            )?,
        })
    }

    /// Ledgers `day`'s report as pending unless the day has a row already: the first body
    /// ledgered is the one every later send repeats.
    pub fn ledger(
        &self,
        day: Date,
        at: Timestamp,
        body: &[u8],
        signature: &str,
    ) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT INTO activity_sends(day, at, body, signature, state, outcome)
             VALUES (?1, ?2, ?3, ?4, 'pending', 'pending')
             ON CONFLICT(day) DO NOTHING",
            params![day.to_string(), at.to_string(), body, signature],
        )?;
        Ok(())
    }

    /// Records that sending `day` came to `to`, and gives the outcome as kept: `detail` in it if
    /// there is any. An error, and nothing changed, when `day` may not come to `to` from its state.
    pub fn outcome(&self, day: Date, to: SendState, detail: &str) -> anyhow::Result<String> {
        let outcome = match detail {
            "" => to.as_str().into(),
            _ => format!("{}: {detail}", to.as_str()),
        };
        let moved = self.conn.execute(
            &format!(
                "UPDATE activity_sends SET state = ?2, outcome = ?3 WHERE day = ?1 AND state IN ({})",
                quoted(to.comes_from())
            ),
            params![day.to_string(), to.as_str(), outcome],
        )?;
        ensure!(
            moved == 1,
            "the usage report of {day} cannot become {outcome} from where it stands"
        );
        Ok(outcome)
    }

    /// Every ledgered send, oldest day first.
    pub fn sends(&self) -> anyhow::Result<Vec<Send>> {
        self.sends_where("", None)
    }

    /// `day`'s ledger row.
    pub fn send(&self, day: Date) -> anyhow::Result<Option<Send>> {
        Ok(self.sends_where("WHERE day = ?1", Some(day))?.pop())
    }

    fn sends_where(&self, filter: &str, day: Option<Date>) -> anyhow::Result<Vec<Send>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT day, at, body, signature, outcome, state FROM activity_sends {filter}
             ORDER BY day"
        ))?;
        let args: Vec<String> = day.iter().map(Date::to_string).collect();
        let rows = st.query_map(rusqlite::params_from_iter(args), |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Vec<u8>>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                {
                    let state: String = r.get(5)?;
                    let known = SendState::ALL.into_iter().find(|s| s.as_str() == state);
                    known.ok_or_else(|| unknown_state(5, "activity_sends", &state))?
                },
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (day, at, body, signature, outcome, state) = row?;
            out.push(Send {
                day: day.parse()?,
                at: at.parse()?,
                body,
                signature,
                state,
                outcome,
            });
        }
        Ok(out)
    }

    /// Adds one to `event` on `day` through `door`, and remembers the first day anything was
    /// counted.
    pub fn count(&self, day: Date, event: Event, door: Option<Door>) -> anyhow::Result<()> {
        let day = day.to_string();
        self.conn.execute(
            "INSERT INTO activity_counts(day, kind, door, n) VALUES (?1, ?2, ?3, 1)
             ON CONFLICT(day, kind, door) DO UPDATE SET n = n + 1",
            params![day, event.as_str(), door.map_or("", Door::as_str)],
        )?;
        self.conn.execute(
            "INSERT OR IGNORE INTO activity_meta(key, value) VALUES ('usage_first_day', ?1)",
            [&day],
        )?;
        Ok(())
    }

    /// Every count of `day`. A row whose kind or door this build does not know is left out.
    pub fn day(&self, day: Date) -> anyhow::Result<Vec<(Event, Option<Door>, u64)>> {
        let mut st = self.conn.prepare(
            "SELECT kind, door, n FROM activity_counts WHERE day = ?1 ORDER BY kind, door",
        )?;
        let rows = st.query_map([day.to_string()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (kind, door, n) = row?;
            let door = match door.as_str() {
                "" => None,
                d => match Door::parse(d) {
                    Some(d) => Some(d),
                    None => continue,
                },
            };
            if let Some(event) = Event::parse(&kind) {
                out.push((event, door, n as u64));
            }
        }
        Ok(out)
    }

    /// Remembers that sending was off at some point on `day`, so neither it nor any day before it
    /// is ever sent: counts made while off stay on this machine.
    pub fn off(&self, day: Date) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT INTO activity_meta(key, value) VALUES ('usage_off_through', ?1)
             ON CONFLICT(key) DO UPDATE SET value = max(value, excluded.value)",
            [day.to_string()],
        )?;
        Ok(())
    }

    /// The first day that may be sent: the first day anything was counted, but never a day on or
    /// before one when sending was off.
    pub fn send_from(&self) -> anyhow::Result<Option<Date>> {
        let first = self.meta_day("usage_first_day")?;
        let off = self.meta_day("usage_off_through")?;
        Ok(match (first, off) {
            (Some(first), Some(off)) => Some(first.max(off.tomorrow()?)),
            (first, _) => first,
        })
    }

    fn meta_day(&self, key: &str) -> anyhow::Result<Option<Date>> {
        let day: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM activity_meta WHERE key = ?1",
                [key],
                |r| r.get(0),
            )
            .optional()?;
        Ok(day.map(|d| d.parse()).transpose()?)
    }

    /// Logs a gap and gives its id and whether it is new. A question whose gap is already open
    /// (`gaps_one_open`) is that gap asked again: it keeps its id and is last asked `at`, so a
    /// question still being asked stays among the newest a recheck reads.
    pub fn log_gap(
        &self,
        at: Timestamp,
        door: Door,
        query: &str,
        area: Option<&str>,
    ) -> anyhow::Result<(i64, bool)> {
        // One write lock over both steps, so no fill or withdraw closes the gap between them.
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let new = tx.execute(
            "INSERT INTO gaps(at, door, query, area) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT DO NOTHING",
            params![at.to_string(), door.as_str(), query, area],
        )? > 0;
        let id = if new {
            tx.last_insert_rowid()
        } else {
            tx.query_row(
                "UPDATE gaps SET at = max(at, ?1) WHERE filled_at IS NULL
                 AND lower(trim(query)) = lower(trim(?2)) RETURNING id",
                params![at.to_string(), query],
                |r| r.get(0),
            )?
        };
        tx.commit()?;
        Ok((id, new))
    }

    /// Takes back a gap still open, and its count on `day`: it was no miss. Its row stays, so its
    /// id never passes to a later gap while a recheck holds it, with an empty filled time that is
    /// neither open nor ever counted as filled.
    pub fn withdraw_gap(&self, id: i64, day: Date, door: Door) -> anyhow::Result<()> {
        let gone = self.conn.execute(
            "UPDATE gaps SET filled_at = '' WHERE id = ?1 AND filled_at IS NULL",
            [id],
        )?;
        if gone > 0 {
            let of = params![day.to_string(), Event::GapLogged.as_str(), door.as_str()];
            self.conn.execute(
                "UPDATE activity_counts SET n = n - 1 WHERE day = ?1 AND kind = ?2 AND door = ?3",
                of,
            )?;
            self.conn.execute(
                "DELETE FROM activity_counts WHERE day = ?1 AND kind = ?2 AND door = ?3 AND n <= 0",
                of,
            )?;
        }
        Ok(())
    }

    /// Open gaps, newest first.
    pub fn open_gaps(&self, limit: usize) -> anyhow::Result<Vec<Gap>> {
        let mut st = self.conn.prepare(
            "SELECT id, at, door, query, area FROM gaps WHERE filled_at IS NULL
             ORDER BY at DESC, id DESC LIMIT ?1",
        )?;
        let rows = st.query_map([limit as i64], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, at, door, query, area) = row?;
            out.push(Gap {
                id,
                at: at.parse()?,
                door: Door::parse(&door).unwrap_or(Door::Other),
                query,
                area,
            });
        }
        Ok(out)
    }

    /// Marks a gap filled at `at`; a gap already filled keeps its first time. Says whether it
    /// was open.
    pub fn fill_gap(&self, id: i64, at: Timestamp) -> anyhow::Result<bool> {
        let filled = self.conn.execute(
            "UPDATE gaps SET filled_at = ?2 WHERE id = ?1 AND filled_at IS NULL",
            params![id, at.to_string()],
        )?;
        Ok(filled > 0)
    }

    pub fn report_miss(&self, at: Timestamp, door: Door, r: &Reported) -> anyhow::Result<i64> {
        self.conn.execute(
            "INSERT INTO misses(at, door, kind, query, expected, truth, source, shown)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                at.to_string(),
                door.as_str(),
                r.kind,
                r.query,
                r.expected,
                r.truth,
                r.source,
                r.shown
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Every reported miss, newest first.
    pub fn misses(&self) -> anyhow::Result<Vec<Miss>> {
        let mut st = self.conn.prepare(
            "SELECT id, at, door, kind, query, expected, truth, source, shown FROM misses
             ORDER BY at DESC, id DESC",
        )?;
        let rows = st.query_map([], |r| {
            let at: String = r.get(1)?;
            Ok(Miss {
                id: r.get(0)?,
                at: at.parse().map_err(|e| {
                    rusqlite::Error::FromSqlConversionFailure(1, Type::Text, Box::new(e))
                })?,
                door: Door::parse(&r.get::<_, String>(2)?).unwrap_or(Door::Other),
                kind: r.get(3)?,
                query: r.get(4)?,
                expected: r.get(5)?,
                truth: r.get(6)?,
                source: r.get(7)?,
                shown: r.get(8)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Keeps a slip, once for its ask, owner and kind: `None` when it was kept already.
    pub fn record_slip(&self, at: Timestamp, s: &NewSlip) -> anyhow::Result<Option<i64>> {
        let state = match s.kind {
            "unshown" => SlipState::Pending,
            _ => SlipState::Kept,
        };
        let n = self.conn.execute(
            "INSERT OR IGNORE INTO slips(at, source, kind, ask, room, asker, owes, asked_at, title,
                                         rel, what, state)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                at.to_string(),
                s.source,
                s.kind,
                s.ask,
                s.room,
                s.asker,
                s.owes,
                s.asked_at.to_string(),
                s.title,
                s.rel,
                s.what,
                state.as_str()
            ],
        )?;
        Ok((n > 0).then(|| self.conn.last_insert_rowid()))
    }

    /// Every slip, newest first.
    pub fn slips(&self) -> anyhow::Result<Vec<Slip>> {
        self.slips_where("1")
    }

    /// The unshown slips not yet posted, oldest first.
    pub fn unposted_slips(&self) -> anyhow::Result<Vec<Slip>> {
        let mut out = self.slips_where("kind = 'unshown' AND state IN ('pending', 'posting')")?;
        out.reverse();
        Ok(out)
    }

    /// Each ask and name it owes kept as shown, with when it was asked.
    pub fn shown(&self) -> anyhow::Result<HashMap<(String, String), Timestamp>> {
        let mut st = self
            .conn
            .prepare("SELECT ask, owes, asked_at FROM room_shown")?;
        let rows = st.query_map([], |r| {
            let at = r.get::<_, String>(2)?.parse().map_err(|e| {
                rusqlite::Error::FromSqlConversionFailure(2, Type::Text, Box::new(e))
            })?;
            Ok(((r.get(0)?, r.get(1)?), at))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Keeps what was seen shown, and drops what was asked before `from`, which no tick raises.
    pub fn keep_shown(
        &self,
        shown: &HashMap<(String, String), Timestamp>,
        from: Timestamp,
    ) -> anyhow::Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        for ((ask, owes), asked_at) in shown {
            tx.execute(
                "INSERT OR IGNORE INTO room_shown(ask, owes, asked_at) VALUES (?1, ?2, ?3)",
                params![ask, owes, asked_at.to_string()],
            )?;
        }
        tx.execute(
            "DELETE FROM room_shown WHERE asked_at < ?1",
            [from.to_string()],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The room is kept before a slip's post is written, so a later tick knows where to look for
    /// it; `None`, when nothing was written there, makes the slip pending again.
    pub fn mark_slip_posting(&self, id: i64, room: Option<&str>) -> anyhow::Result<()> {
        let to = room.map_or(SlipState::Pending, |_| SlipState::Posting);
        self.move_slip(id, to, room, None)
    }

    pub fn mark_slip_posted(&self, id: i64, at: Timestamp) -> anyhow::Result<()> {
        self.move_slip(id, SlipState::Posted, None, Some(at))
    }

    /// The one write of a slip's state. An error, and nothing changed, when the slip may not come
    /// to `to` from the state it is in.
    fn move_slip(
        &self,
        id: i64,
        to: SlipState,
        posting: Option<&str>,
        posted: Option<Timestamp>,
    ) -> anyhow::Result<()> {
        let moved = self.conn.execute(
            &format!(
                "UPDATE slips SET state = ?2, posting = ?3, posted = ?4 WHERE id = ?1 AND state IN ({})",
                quoted(to.comes_from())
            ),
            params![id, to.as_str(), posting, posted.map(|t| t.to_string())],
        )?;
        ensure!(
            moved == 1,
            "unread ask {id} cannot become {} from where it stands",
            to.as_str()
        );
        Ok(())
    }

    /// When brain began raising slips, set by the first call: asks from before it are never
    /// raised, so an update never floods its first tick with old asks.
    pub fn slips_since(&self, now: Timestamp) -> anyhow::Result<Timestamp> {
        self.conn.execute(
            "INSERT OR IGNORE INTO activity_meta(key, value) VALUES ('slips_since', ?1)",
            [now.to_string()],
        )?;
        let at: String = self.conn.query_row(
            "SELECT value FROM activity_meta WHERE key = 'slips_since'",
            [],
            |r| r.get(0),
        )?;
        Ok(at.parse()?)
    }

    fn slips_where(&self, only: &str) -> anyhow::Result<Vec<Slip>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT id, at, source, kind, ask, room, asker, owes, asked_at, title, rel, what, posted,
                    posting, state
             FROM slips WHERE {only} ORDER BY at DESC, id DESC"
        ))?;
        let time = |r: &rusqlite::Row, i: usize| -> rusqlite::Result<Timestamp> {
            r.get::<_, String>(i)?
                .parse()
                .map_err(|e| rusqlite::Error::FromSqlConversionFailure(i, Type::Text, Box::new(e)))
        };
        let rows = st.query_map([], |r| {
            Ok(Slip {
                id: r.get(0)?,
                at: time(r, 1)?,
                source: r.get(2)?,
                kind: r.get(3)?,
                ask: r.get(4)?,
                room: r.get(5)?,
                asker: r.get(6)?,
                owes: r.get(7)?,
                asked_at: time(r, 8)?,
                title: r.get(9)?,
                rel: r.get(10)?,
                what: r.get(11)?,
                state: {
                    let state: String = r.get(14)?;
                    let known = SlipState::ALL.into_iter().find(|s| s.as_str() == state);
                    known.ok_or_else(|| unknown_state(14, "slips", &state))?
                },
                posting: r.get(13)?,
                posted: r
                    .get::<_, Option<String>>(12)?
                    .map(|t| {
                        t.parse().map_err(|e| {
                            rusqlite::Error::FromSqlConversionFailure(12, Type::Text, Box::new(e))
                        })
                    })
                    .transpose()?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// This store's own name, made the first time it is asked for, so a miss is told apart from
    /// one with the same number in another store.
    pub fn store_id(&self) -> anyhow::Result<String> {
        self.conn.execute(
            "INSERT OR IGNORE INTO activity_meta(key, value) VALUES ('store', ?1)",
            [uuid::Uuid::now_v7().to_string()],
        )?;
        Ok(self.conn.query_row(
            "SELECT value FROM activity_meta WHERE key = 'store'",
            [],
            |r| r.get(0),
        )?)
    }

    /// How many gaps were filled at or after `since`.
    pub fn filled_since(&self, since: Timestamp) -> anyhow::Result<usize> {
        let n: i64 = self.conn.query_row(
            "SELECT count(*) FROM gaps WHERE filled_at >= ?1",
            [since.to_string()],
            |r| r.get(0),
        )?;
        Ok(n as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether `sql`, once the `fills` it holds are taken out, still has a word that writes rows.
    /// Comments count too, so nothing here has to tell a comment from a statement. No DELETE is
    /// looked for: `store_migrations_only_add` refuses one, and a new table may say ON DELETE.
    fn writes_beside(sql: &str, fills: &[&str]) -> bool {
        let bare = |sql: String, fill: &&str| sql.replace(fill, "");
        let rest = fills.iter().fold(sql.to_string(), bare);
        rest.to_lowercase()
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .any(|w| matches!(w, "update" | "insert" | "replace"))
    }

    type Steps = Vec<(String, String)>;

    /// The one step that writes rows and is no backfill: it makes the work graph's nodes table
    /// again from its own rows, and a fold brings the work graph none. Only putting those rows
    /// back is let.
    const REMADE: &str = "brain-work/migrations/brain_work/0002_waits.sql";

    /// `sql` without the first line that puts a table's own rows back from the copy set aside.
    fn without_copy_back(sql: &str) -> String {
        let back = sql.lines().find(|line| {
            let rest = line.strip_prefix("INSERT INTO ");
            let table = rest.and_then(|rest| rest.split(' ').next());
            table.is_some_and(|t| *line == format!("INSERT INTO {t} SELECT * FROM {t}_kept;"))
        });
        back.map_or_else(|| sql.to_string(), |line| sql.replacen(line, "", 1))
    }

    /// The `later` steps that write rows, or say so in a comment, and are not among `fills`.
    fn unfilled<'a>(later: &'a Steps, fills: &[&str]) -> Vec<&'a str> {
        let beside = later.iter().filter(|(name, sql)| {
            if Path::new(name).ends_with(REMADE) {
                writes_beside(&without_copy_back(sql), fills)
            } else {
                writes_beside(sql, fills)
            }
        });
        beside.map(|(name, _)| name.as_str()).collect()
    }

    /// Every namespace of `brain.db`: its steps after those that what a fold brings in already
    /// went through, and what a fold runs of them. The hours', money's and the work graph's steps are
    /// read from their files: their crates are built on this one.
    fn namespaces() -> [(Steps, &'static [&'static str]); 6] {
        let after = |m: &db::Migrations, carried: usize| -> Steps {
            let owned = |(n, sql): &(&str, &str)| (n.to_string(), sql.to_string());
            m.steps[carried..].iter().map(owned).collect()
        };
        let text = |path: &Path| std::fs::read_to_string(path).unwrap();
        let folder = |path: &str| -> Steps {
            let steps = std::fs::read_dir(path).unwrap();
            let mut steps: Steps = steps
                .map(|step| step.unwrap().path())
                .filter(|path| path.extension().is_some_and(|e| e == "sql"))
                .map(|path| (path.display().to_string(), text(&path)))
                .collect();
            steps.sort();
            steps
        };
        let mut hours = folder("../brain-hours/migrations/brain_hours");
        hours.remove(0);
        let of_the_store = crate::store::LEGACY_STORE_MIGRATIONS.steps.len();
        [
            (after(crate::store::MIGRATIONS, of_the_store), &[]),
            (after(crate::sessions::BRAIN_SESSIONS_MIGRATIONS, 1), &[]),
            (after(BRAIN_ACTIVITY_MIGRATIONS, 1), FILLS),
            (hours, &[]),
            (folder("../brain-money/migrations/brain_money"), &[]),
            (folder("../brain-work/migrations/brain_work"), &[]),
        ]
    }

    #[test]
    fn only_the_named_step_writes_rows_without_being_a_backfill() {
        let waits = "../brain-work/migrations/brain_work/0002_waits.sql";
        let sql = std::fs::read_to_string(waits).unwrap();
        assert!(writes_beside(&sql, &[]));
        let alone = |name: &str, sql: &str| vec![(name.to_string(), sql.to_string())];
        assert_eq!(unfilled(&alone(waits, &sql), &[]), Vec::<&str>::new());
        // The same statements in any other step, and another table made again.
        let another = "CREATE TABLE slips_kept AS SELECT * FROM slips;
            DROP TABLE slips;
            CREATE TABLE slips(id TEXT PRIMARY KEY);
            INSERT INTO slips SELECT * FROM slips_kept;
            DROP TABLE slips_kept;";
        for (other, sql) in [
            ("../brain-work/migrations/brain_work/0003_waits.sql", &*sql),
            ("../brain-work/migrations/brain_work/10002_waits.sql", &*sql),
            (
                "../brain-money/migrations/brain_money/0002_waits.sql",
                &*sql,
            ),
            (
                "../brain-work/migrations/brain_work/0003_another.sql",
                another,
            ),
        ] {
            assert_eq!(unfilled(&alone(other, sql), &[]), [other]);
        }
        // Another write in the step itself, a second copy back too.
        let back = sql.lines().find(|line| line.starts_with("INSERT INTO "));
        for more in [
            "INSERT INTO slips(x) VALUES ('a');",
            "UPDATE slips SET x = 'a';",
            "REPLACE INTO slips(x) VALUES ('a');",
            "INSERT INTO slips SELECT * FROM slips_kept;",
            back.unwrap(),
        ] {
            let grown = format!("{sql}\n{more}");
            assert_eq!(unfilled(&alone(waits, &grown), &[]), [waits], "{more}");
        }
        // Nor is its one write let when it is no table's own rows put back.
        for only in [
            "INSERT INTO slips(x) VALUES ('a');",
            "INSERT INTO slips SELECT * FROM notes_kept;",
        ] {
            assert_eq!(unfilled(&alone(waits, only), &[]), [waits], "{only}");
        }
    }

    #[test]
    fn every_backfill_of_a_later_step_is_run_on_a_fold() {
        // Each namespace has a folder of steps, so a new one cannot be left out of the list.
        let folders = std::fs::read_dir("..").unwrap();
        let folders = folders
            .flat_map(|krate| std::fs::read_dir(krate.unwrap().path().join("migrations")))
            .flatten()
            .map(|folder| folder.unwrap().file_name().into_string().unwrap())
            .filter(|name| name == "store" || name.starts_with("brain_"));
        assert_eq!(folders.count(), namespaces().len());
        for (mut later, fills) in namespaces() {
            assert_eq!(unfilled(&later, fills), Vec::<&str>::new());
            let planted = "ALTER TABLE t ADD COLUMN x TEXT;\nUPDATE t SET x = 'a';";
            later.push(("planted".into(), planted.into()));
            assert_eq!(unfilled(&later, fills), ["planted"]);
        }
        let later = &BRAIN_ACTIVITY_MIGRATIONS.steps[1..];
        let at = |fill: &str| (0..later.len()).find_map(|i| Some((i, later[i].1.find(fill)?)));
        let in_order = |fills: &[&str]| {
            let at: Vec<_> = fills.iter().map(|fill| at(fill)).collect();
            at.iter().all(Option::is_some) && at.is_sorted_by(|a, b| a < b)
        };
        let across: String = later.iter().map(|(_, sql)| *sql).collect();
        assert!(in_order(FILLS));
        assert!(!in_order(&[FILLS[0], FILLS[0]]) && !in_order(&[&across]));
    }

    #[test]
    fn a_backfill_left_off_the_list_is_caught_however_it_is_written() {
        let add = "ALTER TABLE slips ADD COLUMN x TEXT;";
        for planted in [
            "-- why it is filled\nupdate slips set x = 'a';",
            "UPDATE\n slips SET x = 'a';",
            "-- one; two\nUPDATE slips SET x = 'a';",
            "/* a; b */ Update slips SET x = ';';",
            "INSERT INTO slips(x) VALUES ('a');",
        ] {
            let step = format!("{add}\n{FILL_SLIP_STATES}\n{planted}");
            assert!(writes_beside(&step, FILLS), "{planted}");
        }
        assert!(!writes_beside(&format!("{add}\n{FILL_SLIP_STATES}"), FILLS));
    }
}
