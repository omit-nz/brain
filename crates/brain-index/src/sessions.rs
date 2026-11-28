//! `transcripts.db`: what was said in past sessions, held apart from notes. Unlike the index it
//! is not a cache, and what a person deletes from it stays deleted: nothing of it is left in the
//! file or its log, and a tombstone keeps it from being read again.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::Context;
use brain_note::holds_secret;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use ll_core::rerank::rerank;
use ll_core::scoring::fts_escape_or;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use crate::{RERANK_FLOOR, db};

const MIGRATIONS: &[&str] = &[include_str!("../migrations/sessions/0001_sessions.sql")];

/// Days kept when the person has set none, and the least and most they can set.
pub const DAYS: u16 = 90;
const DAYS_ALLOWED: (u16, u16) = (7, 365);

/// How many of the best word matches the cross-encoder judges.
const JUDGED: usize = 30;

/// A question and the answer to it.
#[derive(Debug, Clone, PartialEq)]
pub struct Exchange {
    /// The question's record.
    pub uuid: String,
    /// Every record whose words are in `text`.
    pub records: Vec<String>,
    pub session: String,
    pub cwd: Option<String>,
    pub branch: Option<String>,
    pub at: Timestamp,
    /// When the last of its words was said.
    pub until: Timestamp,
    /// Said by or to an agent the session started, not by the person.
    pub agent: bool,
    pub text: String,
}

/// What one session file came to.
#[derive(Debug, Default)]
pub struct Parsed {
    pub exchanges: Vec<Exchange>,
    /// A session, a title for it and the title's rank: named by the person 2, by the model 1,
    /// its first turn 0.
    pub titles: Vec<(String, String, u8)>,
    /// Turns left out for what looks like a key.
    pub withheld: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Taken {
    /// Reading is off or paused: nothing was written, and the file is not marked read.
    Off,
    Read {
        stored: usize,
        refused: usize,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Switch {
    On,
    Off,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// `None` until the person has been asked, which reads as off.
    pub switch: Option<Switch>,
    pub paused: bool,
    /// How many days of sessions are kept.
    pub days: u16,
    /// Whether what a session's agents said is read too.
    pub agents: bool,
}

/// A stored exchange that answers.
#[derive(Debug, Clone)]
pub struct Hit {
    pub session: String,
    pub cwd: Option<String>,
    pub title: Option<String>,
    pub at: Timestamp,
    pub agent: bool,
    pub text: String,
    /// The cross-encoder's, when it judged the hits.
    pub score: Option<f32>,
}

/// How much the store holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub exchanges: usize,
    pub sessions: usize,
    /// Turns left out for what looks like a key, over the files read.
    pub withheld: usize,
}

/// What a delete names.
#[derive(Debug, Clone)]
pub enum Which {
    Session(String),
    /// Every exchange with words said from one day to another, both included, as this
    /// computer's time zone has them.
    Days {
        from: Date,
        to: Date,
        folder: Option<PathBuf>,
    },
}

/// What a delete took, or a preview says it would.
#[derive(Debug, Clone, Default)]
pub struct Deleted {
    pub sessions: Vec<String>,
    pub exchanges: usize,
    pub by_folder: BTreeMap<String, usize>,
    /// Another connection held the log, so deleted words may stay in it until it is next cleared.
    pub log_kept: bool,
}

pub struct Sessions {
    conn: Connection,
    now: Timestamp,
}

impl Sessions {
    /// The store at `path`. Opened by another `version` of brain, whose rule may know more keys,
    /// it first drops what now looks like holding one.
    pub fn open(path: &Path, now: Timestamp, version: &str) -> anyhow::Result<Sessions> {
        let conn = db::open(path, MIGRATIONS)?;
        conn.pragma_update(None, "secure_delete", "ON")
            .with_context(|| format!("opening {}", path.display()))?;
        let mut sessions = Sessions { conn, now };
        if meta(&sessions.conn, "brain")?.as_deref() != Some(version) {
            sessions.scrub(version)?;
        }
        Ok(sessions)
    }

    fn scrub(&mut self, version: &str) -> anyhow::Result<()> {
        let tx = write(&mut self.conn)?;
        let ids = ids_where(&tx, "SELECT id, text FROM exchanges", |text| {
            holds_secret(text)
        })?;
        let mut removed = remove(&tx, &ids)?;
        let titles = {
            let mut st = tx.prepare("SELECT session, title FROM titles")?;
            let rows =
                st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        for (session, title) in titles {
            if holds_secret(&title) {
                removed += tx.execute("DELETE FROM titles WHERE session = ?1", [session])?;
            }
        }
        set_meta(&tx, "brain", version)?;
        tx.commit()?;
        if removed > 0 {
            clear_log(&self.conn)?;
        }
        Ok(())
    }

    pub fn settings(&self) -> anyhow::Result<Settings> {
        settings(&self.conn)
    }

    pub fn set_switch(&mut self, switch: Switch) -> anyhow::Result<()> {
        let value = match switch {
            Switch::On => "on",
            Switch::Off => "off",
        };
        set_meta(&self.conn, "switch", value)
    }

    pub fn set_paused(&mut self, paused: bool) -> anyhow::Result<()> {
        set_meta(&self.conn, "paused", flag(paused))
    }

    pub fn set_days(&mut self, days: u16) -> anyhow::Result<()> {
        let (least, most) = DAYS_ALLOWED;
        set_meta(&self.conn, "days", &days.clamp(least, most).to_string())
    }

    pub fn set_agents(&mut self, agents: bool) -> anyhow::Result<()> {
        set_meta(&self.conn, "agents", flag(agents))
    }

    /// The one way anything of a session file is written. The switch, the pause, the skips, the
    /// window and the tombstones are read in the transaction that inserts, so a command run while
    /// a pass reads still holds.
    pub fn take_file(
        &mut self,
        file: &Path,
        state: (u64, i64),
        read: &Parsed,
    ) -> anyhow::Result<Taken> {
        let now = self.now;
        let tx = write(&mut self.conn)?;
        let settings = settings(&tx)?;
        if settings.switch != Some(Switch::On) || settings.paused {
            return Ok(Taken::Off);
        }
        let refusals = Refusals::load(&tx, now, settings.days)?;
        let (mut stored, mut refused) = (0, 0);
        for exchange in &read.exchanges {
            if refusals.refuse(&tx, exchange)? {
                refused += 1;
            } else {
                keep(&tx, exchange)?;
                stored += 1;
            }
        }
        for (session, title, rank) in &read.titles {
            tx.execute(
                "INSERT INTO titles(session, title, rank)
                 SELECT ?1, ?2, ?3
                 WHERE EXISTS (SELECT 1 FROM exchanges WHERE session = ?1 AND agent = 0)
                 ON CONFLICT(session) DO UPDATE SET title = excluded.title, rank = excluded.rank
                 WHERE excluded.rank >= titles.rank",
                params![session, title, rank],
            )?;
        }
        tx.execute(
            "INSERT INTO reads(file, size, mtime_ns, withheld) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(file) DO UPDATE SET size = excluded.size, mtime_ns = excluded.mtime_ns,
                 withheld = excluded.withheld",
            params![key(file), state.0 as i64, state.1, read.withheld as i64],
        )?;
        tx.commit()?;
        Ok(Taken::Read { stored, refused })
    }

    pub fn counts(&self) -> anyhow::Result<Counts> {
        let (exchanges, sessions, withheld): (i64, i64, i64) = self.conn.query_row(
            "SELECT count(*), count(DISTINCT session),
                    (SELECT ifnull(sum(withheld), 0) FROM reads)
             FROM exchanges",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        Ok(Counts {
            exchanges: exchanges as usize,
            sessions: sessions as usize,
            withheld: withheld as usize,
        })
    }

    /// The size and time `file` had when it was last read.
    pub fn read_state(&self, file: &Path) -> anyhow::Result<Option<(u64, i64)>> {
        Ok(self
            .conn
            .query_row(
                "SELECT size, mtime_ns FROM reads WHERE file = ?1",
                [key(file)],
                |r| Ok((r.get::<_, i64>(0)? as u64, r.get(1)?)),
            )
            .optional()?)
    }

    /// Every file is read again: marks are kept by file and a skip is a folder, so what a change
    /// of choice lets in cannot be told apart.
    pub fn forget_reads(&mut self) -> anyhow::Result<()> {
        self.conn.execute("DELETE FROM reads", [])?;
        Ok(())
    }

    /// The exchanges that answer `query`, best first: those sharing a word, judged by the
    /// cross-encoder when `judge` asks.
    pub fn search(&self, query: &str, limit: usize, judge: bool) -> anyhow::Result<Vec<Hit>> {
        if judge {
            crate::embed::runtime().context("reranking needs ONNX Runtime")?;
        }
        let words = fts_escape_or(query);
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let mut st = self.conn.prepare(
            "SELECT e.session, e.cwd, t.title, e.at, e.agent, e.text
             FROM exchanges_fts JOIN exchanges e ON e.id = exchanges_fts.rowid
             LEFT JOIN titles t ON t.session = e.session
             WHERE exchanges_fts MATCH ?1 ORDER BY bm25(exchanges_fts), e.at DESC LIMIT ?2",
        )?;
        let rows = st.query_map(params![words, JUDGED as i64], |r| {
            Ok((
                Hit {
                    session: r.get(0)?,
                    cwd: r.get(1)?,
                    title: r.get(2)?,
                    at: Timestamp::UNIX_EPOCH,
                    agent: r.get(4)?,
                    text: r.get(5)?,
                    score: None,
                },
                r.get::<_, i64>(3)?,
            ))
        })?;
        let mut hits = Vec::new();
        for row in rows {
            let (mut hit, at) = row?;
            hit.at = Timestamp::from_millisecond(at)?;
            hits.push(hit);
        }
        if judge && !hits.is_empty() {
            let docs: Vec<(String, String)> = hits
                .iter()
                .enumerate()
                .map(|(i, h)| {
                    let title = h.title.as_deref().unwrap_or_default();
                    (i.to_string(), format!("{title}\n{}", h.text))
                })
                .collect();
            let order = rerank(query, &docs, docs.len());
            // A cross-encoder that scored nothing leaves the word order, unjudged.
            if !order.is_empty() {
                let mut found: Vec<Option<Hit>> = hits.into_iter().map(Some).collect();
                hits = order
                    .iter()
                    .filter(|r| r.score >= RERANK_FLOOR)
                    .filter_map(|r| {
                        found[r.index].take().map(|mut h| {
                            h.score = Some(r.score as f32);
                            h
                        })
                    })
                    .collect();
            }
        }
        hits.truncate(limit);
        Ok(hits)
    }

    /// What `delete` would take, taking nothing.
    pub fn preview(&self, which: &Which) -> anyhow::Result<Deleted> {
        Ok(matching(&self.conn, which)?.1)
    }

    /// Takes what `which` names out of the store, and keeps it from being read again, whether or
    /// not any of it has been read yet.
    pub fn delete(&mut self, which: &Which, now: Timestamp) -> anyhow::Result<Deleted> {
        let tx = write(&mut self.conn)?;
        let (ids, mut deleted) = matching(&tx, which)?;
        let made = now.as_millisecond();
        for id in &ids {
            tx.execute(
                "INSERT OR IGNORE INTO tombstones(kind, value, made)
                 SELECT 'record', record, ?2 FROM records WHERE exchange = ?1",
                params![id, made],
            )?;
        }
        match which {
            Which::Session(session) => tx.execute(
                "INSERT OR IGNORE INTO tombstones(kind, value, made) VALUES ('session', ?1, ?2)",
                params![session, made],
            )?,
            Which::Days { from, to, folder } => tx.execute(
                "INSERT OR IGNORE INTO tombstones(kind, value, last, folder, made)
                 VALUES ('days', ?1, ?2, ?3, ?4)",
                params![
                    from.to_string(),
                    to.to_string(),
                    folder.as_deref().map(key).unwrap_or_default(),
                    made
                ],
            )?,
        };
        remove(&tx, &ids)?;
        tx.commit()?;
        deleted.log_kept = !clear_log(&self.conn)?;
        Ok(deleted)
    }

    /// Drops what is older than the window, and says how many.
    pub fn prune(&mut self, now: Timestamp) -> anyhow::Result<usize> {
        self.removal(|tx| {
            let oldest = oldest(now, settings(tx)?.days)?.as_millisecond();
            ids(tx, "SELECT id FROM exchanges WHERE at < ?1", [oldest])
        })
    }

    /// Leaves `folder` and everything under it out from now on, and drops what it already gave.
    pub fn skip(&mut self, folder: &Path) -> anyhow::Result<usize> {
        self.removal(|tx| {
            tx.execute(
                "INSERT OR IGNORE INTO skips(folder) VALUES (?1)",
                [key(folder)],
            )?;
            ids_where(tx, "SELECT id, ifnull(cwd, '') FROM exchanges", |cwd| {
                under(cwd, folder)
            })
        })
    }

    pub fn unskip(&mut self, folder: &Path) -> anyhow::Result<()> {
        self.conn
            .execute("DELETE FROM skips WHERE folder = ?1", [key(folder)])?;
        self.forget_reads()
    }

    /// The folders left out.
    pub fn skipped(&self) -> anyhow::Result<Vec<PathBuf>> {
        skips(&self.conn)
    }

    /// Drops what agents said, and says how many exchanges that was.
    pub fn drop_agents(&mut self) -> anyhow::Result<usize> {
        self.removal(|tx| ids(tx, "SELECT id FROM exchanges WHERE agent = ?1", [1]))
    }

    /// Takes out the exchanges `chosen` names in one transaction, leaving no bytes of them.
    fn removal(
        &mut self,
        chosen: impl FnOnce(&Connection) -> anyhow::Result<Vec<i64>>,
    ) -> anyhow::Result<usize> {
        let tx = write(&mut self.conn)?;
        let ids = chosen(&tx)?;
        let removed = remove(&tx, &ids)?;
        tx.commit()?;
        if removed > 0 {
            clear_log(&self.conn)?;
        }
        Ok(removed)
    }
}

/// An immediate transaction: what is read in it cannot change before what is written.
fn write(conn: &mut Connection) -> anyhow::Result<Transaction<'_>> {
    Ok(conn.transaction_with_behavior(TransactionBehavior::Immediate)?)
}

fn flag(on: bool) -> &'static str {
    if on { "1" } else { "0" }
}

/// How a path is kept and compared.
fn key(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn under(cwd: &str, folder: &Path) -> bool {
    !cwd.is_empty() && Path::new(cwd).starts_with(folder)
}

fn meta(conn: &Connection, key: &str) -> anyhow::Result<Option<String>> {
    Ok(conn
        .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
        .optional()?)
}

fn set_meta(conn: &Connection, key: &str, value: &str) -> anyhow::Result<()> {
    conn.execute(
        "INSERT INTO meta(key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [key, value],
    )?;
    Ok(())
}

fn settings(conn: &Connection) -> anyhow::Result<Settings> {
    let (least, most) = DAYS_ALLOWED;
    Ok(Settings {
        switch: match meta(conn, "switch")?.as_deref() {
            Some("on") => Some(Switch::On),
            Some(_) => Some(Switch::Off),
            None => None,
        },
        paused: meta(conn, "paused")?.as_deref() == Some("1"),
        days: meta(conn, "days")?
            .and_then(|d| d.parse::<u16>().ok())
            .map_or(DAYS, |d| d.clamp(least, most)),
        agents: meta(conn, "agents")?.as_deref() == Some("1"),
    })
}

/// The oldest moment the window keeps.
fn oldest(now: Timestamp, days: u16) -> anyhow::Result<Timestamp> {
    Ok(now.checked_sub(SignedDuration::from_hours(24 * i64::from(days)))?)
}

fn skips(conn: &Connection) -> anyhow::Result<Vec<PathBuf>> {
    let mut st = conn.prepare("SELECT folder FROM skips ORDER BY folder")?;
    let rows = st.query_map([], |r| r.get::<_, String>(0))?;
    Ok(rows
        .map(|r| r.map(PathBuf::from))
        .collect::<Result<_, _>>()?)
}

fn day_of(at: Timestamp) -> Date {
    at.to_zoned(TimeZone::system()).date()
}

/// What keeps an exchange out.
struct Refusals {
    oldest: Timestamp,
    skips: Vec<PathBuf>,
    days: Vec<(Date, Date, String)>,
}

impl Refusals {
    fn load(conn: &Connection, now: Timestamp, days: u16) -> anyhow::Result<Refusals> {
        let mut st =
            conn.prepare("SELECT value, last, folder FROM tombstones WHERE kind = 'days'")?;
        let rows = st.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        let mut ranges = Vec::new();
        for row in rows {
            let (from, to, folder) = row?;
            ranges.push((from.parse()?, to.parse()?, folder));
        }
        Ok(Refusals {
            oldest: oldest(now, days)?,
            skips: skips(conn)?,
            days: ranges,
        })
    }

    fn refuse(&self, conn: &Connection, exchange: &Exchange) -> anyhow::Result<bool> {
        let cwd = exchange.cwd.as_deref().unwrap_or_default();
        let (first, last) = (day_of(exchange.at), day_of(exchange.until));
        let dated = self.days.iter().any(|(from, to, folder)| {
            first <= *to && last >= *from && (folder.is_empty() || under(cwd, Path::new(folder)))
        });
        if exchange.at < self.oldest || dated || self.skips.iter().any(|s| under(cwd, s)) {
            return Ok(true);
        }
        let mut dead =
            conn.prepare_cached("SELECT 1 FROM tombstones WHERE kind = ?1 AND value = ?2")?;
        if dead.exists(["session", &exchange.session])? {
            return Ok(true);
        }
        for record in exchange.records.iter().chain([&exchange.uuid]) {
            if dead.exists(["record", record])? {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// Stores `exchange`, or only what it was seen with when the stored one holds records it lacks:
/// a fork may hold a shorter copy under another session id.
fn keep(conn: &Connection, exchange: &Exchange) -> anyhow::Result<()> {
    let records: BTreeSet<&str> = exchange
        .records
        .iter()
        .chain([&exchange.uuid])
        .map(String::as_str)
        .collect();
    let stored: Option<i64> = conn
        .query_row(
            "SELECT id FROM exchanges WHERE uuid = ?1",
            [&exchange.uuid],
            |r| r.get(0),
        )
        .optional()?;
    let replaces = match stored {
        Some(id) => {
            let mut st =
                conn.prepare_cached("SELECT record FROM records WHERE exchange = ?1 AND held")?;
            let held = st
                .query_map([id], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            held.iter().all(|record| records.contains(record.as_str()))
        }
        None => true,
    };
    let id = match stored {
        Some(id) => id,
        None => {
            conn.execute(
                "INSERT INTO exchanges(uuid, session, at, until, agent, text)
                 VALUES (?1, '', 0, 0, 0, '')",
                [&exchange.uuid],
            )?;
            conn.last_insert_rowid()
        }
    };
    if replaces {
        conn.execute(
            "UPDATE exchanges SET session = ?2, cwd = ?3, branch = ?4, at = ?5, agent = ?6,
                 text = ?7, until = ?8
             WHERE id = ?1",
            params![
                id,
                exchange.session,
                exchange.cwd,
                exchange.branch,
                exchange.at.as_millisecond(),
                exchange.agent,
                exchange.text,
                exchange.until.as_millisecond()
            ],
        )?;
    }
    for record in records {
        conn.execute(
            "INSERT INTO records(exchange, record, held) VALUES (?1, ?2, ?3)
             ON CONFLICT(exchange, record) DO UPDATE SET held = max(held, excluded.held)",
            params![id, record, replaces],
        )?;
    }
    conn.execute(
        "INSERT OR IGNORE INTO seen(exchange, session) VALUES (?1, ?2)",
        params![id, exchange.session],
    )?;
    Ok(())
}

/// The ids of the exchanges `which` names, and what taking them would come to.
fn matching(conn: &Connection, which: &Which) -> anyhow::Result<(Vec<i64>, Deleted)> {
    let mut st = conn.prepare(
        "SELECT id, session, cwd, at, until,
                EXISTS (SELECT 1 FROM seen WHERE seen.exchange = exchanges.id AND seen.session = ?1)
         FROM exchanges",
    )?;
    let named = match which {
        Which::Session(session) => session.as_str(),
        Which::Days { .. } => "",
    };
    let rows = st.query_map([named], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, i64>(4)?,
            r.get::<_, bool>(5)?,
        ))
    })?;
    let mut ids = Vec::new();
    let mut out = Deleted::default();
    let mut sessions = BTreeSet::new();
    for row in rows {
        let (id, session, cwd, at, until, seen) = row?;
        let named = match which {
            Which::Session(_) => seen,
            Which::Days { from, to, folder } => {
                let first = day_of(Timestamp::from_millisecond(at)?);
                let last = day_of(Timestamp::from_millisecond(until)?);
                // Any of its words said in those days.
                first <= *to
                    && last >= *from
                    && folder
                        .as_deref()
                        .is_none_or(|f| under(cwd.as_deref().unwrap_or_default(), f))
            }
        };
        if named {
            ids.push(id);
            sessions.insert(session);
            let folder = cwd.unwrap_or_else(|| "(no folder)".into());
            *out.by_folder.entry(folder).or_insert(0) += 1;
        }
    }
    out.exchanges = ids.len();
    out.sessions = sessions.into_iter().collect();
    Ok((ids, out))
}

fn ids(conn: &Connection, sql: &str, args: [i64; 1]) -> anyhow::Result<Vec<i64>> {
    let mut st = conn.prepare(sql)?;
    let rows = st.query_map(args, |r| r.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The ids of the rows of `sql`, an id and a text, whose text `taken` takes.
fn ids_where(
    conn: &Connection,
    sql: &str,
    taken: impl Fn(&str) -> bool,
) -> anyhow::Result<Vec<i64>> {
    let mut st = conn.prepare(sql)?;
    let mut rows = st.query([])?;
    let mut ids = Vec::new();
    while let Some(row) = rows.next()? {
        if taken(&row.get::<_, String>(1)?) {
            ids.push(row.get(0)?);
        }
    }
    Ok(ids)
}

/// Every removal: the exchanges, and the titles of sessions left with none.
fn remove(conn: &Connection, ids: &[i64]) -> anyhow::Result<usize> {
    let mut st = conn.prepare("DELETE FROM exchanges WHERE id = ?1")?;
    for id in ids {
        st.execute([id])?;
    }
    conn.execute(
        "DELETE FROM titles WHERE session NOT IN (SELECT session FROM exchanges)",
        [],
    )?;
    Ok(ids.len())
}

/// Folds the log into the store and empties it; false when another connection kept it.
fn clear_log(conn: &Connection) -> anyhow::Result<bool> {
    let busy: i64 = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
    Ok(busy == 0)
}
