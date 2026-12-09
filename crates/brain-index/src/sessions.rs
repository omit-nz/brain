//! `transcripts.db`: what was said in past sessions, held apart from notes. Unlike the index it
//! is not a cache, and what a person deletes from it stays deleted: nothing of it is left in the
//! file or its log, and a tombstone keeps it from being read again.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::Context;
use brain_note::holds_secret;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use ll_core::rerank::rerank;
use ll_core::scoring::fts_escape_or;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

pub use crate::db::Newer;
use crate::search::{every_word, holds_alone, is_topic};
use crate::{RERANK_FLOOR, db};

const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/sessions/0001_sessions.sql"),
    include_str!("../migrations/sessions/0002_typed.sql"),
    include_str!("../migrations/sessions/0003_folder_words.sql"),
];

/// Days kept when the person has set none, and the least and most they can set.
pub const DAYS: u16 = 90;
const DAYS_ALLOWED: (u16, u16) = (7, 365);

/// How many of the best word matches the cross-encoder judges.
const JUDGED: usize = 30;

/// How many of a session's best word matches come before any session's next ones in a second cut
/// as long as the first: one long session never fills every place.
const JUDGED_PER_SESSION: i64 = 3;

/// How many sessions working in a folder the question names are judged beside the word matches,
/// newest first, each by its newest exchange: a busy folder never crowds out what was said
/// elsewhere, and a folder's words never crowd out what was said.
const JUDGED_BY_FOLDER: usize = 10;

type Candidate = (Hit, i64, i64, Option<String>);

/// A row of the candidates `search` judges: the hit, when it was said, its id and its folder.
fn candidate(r: &rusqlite::Row) -> rusqlite::Result<Candidate> {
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
        r.get(3)?,
        r.get(6)?,
        r.get(7)?,
    ))
}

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
    /// The person typed its question into a session already running.
    pub typed: bool,
    pub text: String,
    /// The question the person typed, as a title shows it.
    pub title: Option<String>,
}

/// Where the person last typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Typed {
    pub cwd: Option<String>,
    pub branch: Option<String>,
}

/// What one session file came to.
#[derive(Debug, Default)]
pub struct Parsed {
    pub exchanges: Vec<Exchange>,
    /// A session, a name it was given and the name's rank: by the person 2, by the model 1.
    pub titles: Vec<(String, String, u8)>,
    /// Turns left out for what looks like a key.
    pub withheld: usize,
    /// Whether what agents said was asked for.
    pub agents: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Taken {
    /// Reading is off or paused, or what it reads changed since the file was parsed: nothing was
    /// written, and the file is not marked read.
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
    /// computer's time zone has them; of these folders, each as one spelling of it, or of any
    /// when none is named.
    Days {
        from: Date,
        to: Date,
        folders: Vec<PathBuf>,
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

/// What a skip or an unticking dropped.
#[derive(Debug, Clone, Copy, Default)]
pub struct Removed {
    pub exchanges: usize,
    /// As [`Deleted::log_kept`].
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
        let mut conn = db::open(path, MIGRATIONS, db::Durability::Normal)?;
        let unfilled: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM exchanges WHERE folder IS NULL)",
            [],
            |r| r.get(0),
        )?;
        if unfilled {
            let tx = write(&mut conn)?;
            fill_folders(&tx)?;
            tx.commit()?;
        }
        let mut sessions = Sessions { conn, now };
        if meta(&sessions.conn, "brain")?.as_deref() != Some(version) {
            sessions.scrub(version)?;
        }
        Ok(sessions)
    }

    /// `open`, for a store the person may never have switched on: `None`, and nothing made,
    /// when there is none.
    pub fn open_existing(
        path: &Path,
        now: Timestamp,
        version: &str,
    ) -> anyhow::Result<Option<Sessions>> {
        if !path.is_file() {
            return Ok(None);
        }
        Sessions::open(path, now, version).map(Some)
    }

    /// Where the person last typed in the `within_ms` up to `at_ms`, both ends included.
    pub fn typed_before(&self, at_ms: i64, within_ms: i64) -> anyhow::Result<Option<Typed>> {
        Ok(self
            .conn
            .query_row(
                "SELECT cwd, branch FROM exchanges
                 WHERE typed = 1 AND at BETWEEN ?1 AND ?2 ORDER BY at DESC LIMIT 1",
                [at_ms - within_ms, at_ms],
                |r| {
                    Ok(Typed {
                        cwd: r.get(0)?,
                        branch: r.get(1)?,
                    })
                },
            )
            .optional()?)
    }

    fn scrub(&mut self, version: &str) -> anyhow::Result<()> {
        let tx = write(&mut self.conn)?;
        let ids = ids_where(&tx, "SELECT id, text FROM exchanges", holds_secret)?;
        let mut removed = remove(&tx, &ids)?;
        let titled = ids_where(
            &tx,
            "SELECT id, ifnull(title, '') FROM exchanges",
            holds_secret,
        )?;
        for id in titled {
            removed += tx.execute("UPDATE exchanges SET title = NULL WHERE id = ?1", [id])?;
        }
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

    /// The one way anything of a session file is written. The switch, the pause, the agents
    /// choice, the skips, the window and the tombstones are read in the transaction that
    /// inserts, so a command run while a pass reads still holds.
    pub fn take_file(
        &mut self,
        file: &Path,
        state: (u64, i64),
        read: &Parsed,
    ) -> anyhow::Result<Taken> {
        let now = self.now;
        let tx = write(&mut self.conn)?;
        let settings = settings(&tx)?;
        if settings.switch != Some(Switch::On) || settings.paused || settings.agents != read.agents
        {
            return Ok(Taken::Off);
        }
        let refusals = Refusals::load(&tx, now, settings.days)?;
        let (mut stored, mut refused) = (0, 0);
        // A name this file gives a session may be made from words refused here.
        let mut unnamed = BTreeSet::new();
        for exchange in &read.exchanges {
            if refusals.refuse(&tx, exchange)? {
                refused += 1;
                if !exchange.agent {
                    unnamed.insert(&exchange.session);
                }
            } else {
                keep(&tx, exchange)?;
                stored += 1;
            }
        }
        for (session, title, rank) in &read.titles {
            if unnamed.contains(session) {
                continue;
            }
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
        fill_folders(&tx)?;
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
        self.state("SELECT size, mtime_ns FROM reads WHERE file = ?1", file)
    }

    fn state(&self, sql: &str, file: &Path) -> anyhow::Result<Option<(u64, i64)>> {
        Ok(self
            .conn
            .query_row(sql, [key(file)], |r| {
                Ok((r.get::<_, i64>(0)? as u64, r.get(1)?))
            })
            .optional()?)
    }

    /// Every file is read again: marks are kept by file and a skip is a folder, so what a change
    /// of choice lets in cannot be told apart.
    pub fn forget_reads(&mut self) -> anyhow::Result<()> {
        self.conn.execute("DELETE FROM reads", [])?;
        Ok(())
    }

    /// The exchanges that answer `query`, best first: those sharing a word, judged by the
    /// cross-encoder when `judge` asks. As in a search of notes, a query that names a topic also
    /// keeps the judged exchanges holding every word of it that names something. The session
    /// named `asking` is left out: what it is asking now is no answer to it.
    pub fn search(
        &self,
        query: &str,
        limit: usize,
        judge: bool,
        asking: Option<&str>,
    ) -> anyhow::Result<Vec<Hit>> {
        if judge {
            crate::embed::runtime().context("reranking needs ONNX Runtime")?;
        }
        // SQLite reads a NUL as the end of a string, so it parts words as a space does.
        let query = &query.replace('\0', " ");
        let words = fts_escape_or(query);
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let mut st = self.conn.prepare(
            // A question about who is working on something asks about sessions: each session
            // first by its few best exchanges, by words (`?5` 1) or by time (`?5` 0). A session
            // nobody named is titled by the first question still held.
            "SELECT e.session, e.cwd,
                    ifnull(t.title, (SELECT f.title FROM exchanges f
                                     WHERE f.session = e.session AND f.title IS NOT NULL
                                     ORDER BY f.at LIMIT 1)),
                    e.at, e.agent, e.text, e.id, e.folder
             FROM (SELECT id, words, row_number() OVER (PARTITION BY session
                                                       ORDER BY words * ?5, at DESC) AS nth
                   FROM (SELECT e.id, e.session, e.at, bm25(exchanges_fts) AS words
                         FROM exchanges_fts JOIN exchanges e ON e.id = exchanges_fts.rowid
                         WHERE exchanges_fts MATCH ?1 AND e.session IS NOT ?3)) best
             JOIN exchanges e ON e.id = best.id
             LEFT JOIN titles t ON t.session = e.session
             ORDER BY best.nth > ?4, best.words * ?5, e.at DESC LIMIT ?2",
        )?;
        let said = format!("text : ({words})");
        let cut = JUDGED as i64;
        // The best word matches as they come, and again with each session's few best first.
        let mut rows = st
            .query_map(params![said, cut, asking, i64::MAX, 1], candidate)?
            .collect::<Result<Vec<_>, _>>()?;
        rows.extend(
            st.query_map(params![said, cut, asking, JUDGED_PER_SESSION, 1], candidate)?
                .collect::<Result<Vec<_>, _>>()?,
        );
        let worked_in = format!("folder : ({words})");
        let mut names = HashMap::new();
        let mut by_folder = HashSet::new();
        for row in st.query_map(params![worked_in, -1, asking, 1, 0], candidate)? {
            if by_folder.len() == JUDGED_BY_FOLDER {
                break;
            }
            let row = row?;
            let folder = row.3.clone().unwrap_or_default();
            if !names.contains_key(&folder) {
                names.insert(folder.clone(), names_folder(query, Some(&folder))?);
            }
            if names[&folder] && by_folder.insert(row.0.session.clone()) {
                rows.push(row);
            }
        }
        let mut hits = Vec::new();
        let mut ids = Vec::new();
        let mut folders = Vec::new();
        for (mut hit, at, id, folder) in rows {
            if ids.contains(&id) {
                continue;
            }
            ids.push(id);
            folders.push(folder);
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
            let holding = match every_word(query).filter(|_| is_topic(query)) {
                Some(every) => self
                    .conn
                    .prepare("SELECT rowid FROM exchanges_fts WHERE exchanges_fts MATCH ?1")?
                    // Said, not worked in: a folder's words never count as holding them.
                    .query_map([format!("text : ({every})")], |r| r.get(0))?
                    .collect::<Result<HashSet<i64>, _>>()?,
                None => HashSet::new(),
            };
            // A cross-encoder that scored nothing leaves the word order, unjudged.
            if !order.is_empty() {
                let named = folders
                    .iter()
                    .map(|f| names_folder(query, f.as_deref()))
                    .collect::<anyhow::Result<Vec<bool>>>()?;
                let mut found: Vec<Option<Hit>> = hits.into_iter().map(Some).collect();
                let mut kept: Vec<(bool, Hit)> = order
                    .iter()
                    .filter_map(|r| {
                        let judged = r.score >= RERANK_FLOOR || holding.contains(&ids[r.index]);
                        (judged || named[r.index]).then_some(())?;
                        found[r.index].take().map(|mut h| {
                            h.score = Some(r.score as f32);
                            (!judged, h)
                        })
                    })
                    .collect();
                // What only its folder keeps comes after what was judged to answer, newest first:
                // the judge has no say on which of a folder's sessions is working there now.
                kept.sort_by_key(|(by_folder, h)| {
                    (*by_folder, std::cmp::Reverse(by_folder.then_some(h.at)))
                });
                hits = kept.into_iter().map(|(_, h)| h).collect();
            }
        }
        // Each session once, by the exchange that came first in that order.
        let mut listed = HashSet::new();
        hits.retain(|h| listed.insert(h.session.clone()));
        hits.truncate(limit);
        Ok(hits)
    }

    /// What `delete` would take, taking nothing.
    pub fn preview(&self, which: &Which, gone: &BTreeSet<String>) -> anyhow::Result<Deleted> {
        Ok(matching(&self.conn, which, gone)?.1)
    }

    /// Takes what `which` names out of the store, and keeps it from being read again, whether or
    /// not any of it has been read yet. `gone` is the record ids the session files hold of what
    /// is named: a copy of a session carries them under another id.
    pub fn delete(
        &mut self,
        which: &Which,
        gone: &BTreeSet<String>,
        now: Timestamp,
    ) -> anyhow::Result<Deleted> {
        let tx = write(&mut self.conn)?;
        let (ids, mut deleted) = matching(&tx, which, gone)?;
        let made = now.as_millisecond();
        for id in &ids {
            tx.execute(
                "INSERT OR IGNORE INTO tombstones(kind, value, made)
                 SELECT 'record', record, ?2 FROM records WHERE exchange = ?1",
                params![id, made],
            )?;
        }
        refuse_records(&tx, gone, made)?;
        match which {
            Which::Session(session) => {
                tx.execute(
                    "INSERT OR IGNORE INTO tombstones(kind, value, made)
                     VALUES ('session', ?1, ?2)",
                    params![session, made],
                )?;
            }
            Which::Days { from, to, folders } => {
                let mut named: Vec<String> = folders.iter().map(|f| key(f)).collect();
                if named.is_empty() {
                    named.push(String::new());
                }
                for folder in named {
                    tx.execute(
                        "INSERT OR IGNORE INTO tombstones(kind, value, last, folder, made)
                         VALUES ('days', ?1, ?2, ?3, ?4)",
                        params![from.to_string(), to.to_string(), folder, made],
                    )?;
                }
            }
        };
        remove(&tx, &ids)?;
        tx.commit()?;
        deleted.log_kept = !clear_log(&self.conn)?;
        Ok(deleted)
    }

    /// The sessions a person deleted.
    pub fn deleted_sessions(&self) -> anyhow::Result<BTreeSet<String>> {
        let mut st = self
            .conn
            .prepare("SELECT value FROM tombstones WHERE kind = 'session'")?;
        let rows = st.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The size and time a deleted session's `file` had when its record ids were last taken.
    pub fn buried(&self, file: &Path) -> anyhow::Result<Option<(u64, i64)>> {
        self.state("SELECT size, mtime_ns FROM buried WHERE file = ?1", file)
    }

    /// The record ids of a deleted session's `file`: said after the delete, they are refused in
    /// a copy too, and what already holds one goes.
    pub fn bury(
        &mut self,
        file: &Path,
        state: (u64, i64),
        records: &BTreeSet<String>,
        now: Timestamp,
    ) -> anyhow::Result<()> {
        let tx = write(&mut self.conn)?;
        refuse_records(&tx, records, now.as_millisecond())?;
        let ids = holding(&tx, records)?.into_iter().collect::<Vec<_>>();
        let removed = remove(&tx, &ids)?;
        tx.execute(
            "INSERT INTO buried(file, size, mtime_ns) VALUES (?1, ?2, ?3)
             ON CONFLICT(file) DO UPDATE SET size = excluded.size, mtime_ns = excluded.mtime_ns",
            params![key(file), state.0 as i64, state.1],
        )?;
        tx.commit()?;
        if removed > 0 {
            clear_log(&self.conn)?;
        }
        Ok(())
    }

    /// Takes over from the store at `old` what is never to be read: its tombstones and the
    /// folders left out.
    pub fn take_over(&mut self, old: &Path) -> anyhow::Result<()> {
        let from = db::open(old, MIGRATIONS, db::Durability::Normal)?;
        let tombstones = {
            let mut st = from.prepare("SELECT kind, value, last, folder, made FROM tombstones")?;
            let rows = st.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            })?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let folders = skips(&from)?;
        let tx = write(&mut self.conn)?;
        for (kind, value, last, folder, made) in tombstones {
            tx.execute(
                "INSERT OR IGNORE INTO tombstones(kind, value, last, folder, made)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![kind, value, last, folder, made],
            )?;
        }
        for folder in folders {
            tx.execute(
                "INSERT OR IGNORE INTO skips(folder) VALUES (?1)",
                [key(&folder)],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Drops what is older than the window, and says how many.
    pub fn prune(&mut self, now: Timestamp) -> anyhow::Result<usize> {
        let removed = self.removal(|tx| {
            let oldest = oldest(now, settings(tx)?.days)?.as_millisecond();
            ids(tx, "SELECT id FROM exchanges WHERE at < ?1", [oldest])
        })?;
        Ok(removed.exchanges)
    }

    /// Leaves `folder` and everything under it out from now on, and drops what it already gave.
    pub fn skip(&mut self, folder: &Path) -> anyhow::Result<Removed> {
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

    /// Drops what agents said.
    pub fn drop_agents(&mut self) -> anyhow::Result<Removed> {
        self.removal(|tx| ids(tx, "SELECT id FROM exchanges WHERE agent = ?1", [1]))
    }

    /// Takes out the exchanges `chosen` names in one transaction, leaving no bytes of them.
    fn removal(
        &mut self,
        chosen: impl FnOnce(&Connection) -> anyhow::Result<Vec<i64>>,
    ) -> anyhow::Result<Removed> {
        let tx = write(&mut self.conn)?;
        let ids = chosen(&tx)?;
        let exchanges = remove(&tx, &ids)?;
        tx.commit()?;
        let log_kept = exchanges > 0 && !clear_log(&self.conn)?;
        Ok(Removed {
            exchanges,
            log_kept,
        })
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

/// Whether a session's folder is `folder` or under it.
pub fn under(cwd: &str, folder: &Path) -> bool {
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

/// The day `at` falls on, as this computer's time zone has it.
pub fn day_of(at: Timestamp) -> Date {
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

/// Gives each exchange whose folder is not yet worked out the words of the folder it was said in.
fn fill_folders(conn: &Connection) -> anyhow::Result<()> {
    let cwds = conn
        .prepare("SELECT DISTINCT ifnull(cwd, '') FROM exchanges WHERE folder IS NULL")?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for cwd in cwds {
        conn.execute(
            "UPDATE exchanges SET folder = ?2 WHERE folder IS NULL AND ifnull(cwd, '') = ?1",
            params![cwd, folder_words(Path::new(&cwd))],
        )?;
    }
    Ok(())
}

/// Whether `query` holds every word of the folder an exchange was said in, matched as the index
/// matches words: a question naming the work a folder is named for asks about the sessions there,
/// whatever was said in them. A folder named in one word is a common word (crates, kiln,
/// Documents), not the name of a piece of work.
fn names_folder(query: &str, folder: Option<&str>) -> anyhow::Result<bool> {
    match folder
        .and_then(every_word)
        .filter(|every| every.split_whitespace().count() > 1)
    {
        Some(every) => holds_alone(&every, "", query),
        None => Ok(false),
    }
}

/// The words a session's folder names its work by: its name split on `-` and `_`, so
/// `deck-process` reads as `deck process`. None for a folder that names no work: home, the temp
/// folder, or a repository's main checkout, which holds a `.git` folder where a worktree holds a
/// `.git` file, so every session there would match the repository's name. Worked out from the disk
/// as it is when the exchange is stored, or when an older store is first opened, and never again
/// while its folder stays the same: a main checkout gone by then reads as any other folder.
fn folder_words(cwd: &Path) -> String {
    let generic = [Some(std::env::temp_dir()), std::env::home_dir()]
        .into_iter()
        .flatten()
        .chain(["/tmp", "/private/tmp"].map(PathBuf::from))
        .any(|p| p == cwd)
        || cwd.join(".git").is_dir();
    match cwd.file_name() {
        Some(name) if !generic => name.to_string_lossy().replace(['-', '_'], " "),
        _ => String::new(),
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
                 text = ?7, until = ?8, title = ?9,
                 folder = CASE WHEN cwd IS ?3 THEN folder END
             WHERE id = ?1",
            params![
                id,
                exchange.session,
                exchange.cwd,
                exchange.branch,
                exchange.at.as_millisecond(),
                exchange.agent,
                exchange.text,
                exchange.until.as_millisecond(),
                exchange.title
            ],
        )?;
    }
    // A copy that holds the exchange as its first cannot tell it from the prompt the session
    // was started with, so what a fuller file said of it stands.
    conn.execute(
        "UPDATE exchanges SET typed = max(typed, ?2) WHERE id = ?1",
        params![id, exchange.typed],
    )?;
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

fn refuse_records(conn: &Connection, records: &BTreeSet<String>, made: i64) -> anyhow::Result<()> {
    let mut st = conn
        .prepare("INSERT OR IGNORE INTO tombstones(kind, value, made) VALUES ('record', ?1, ?2)")?;
    for record in records {
        st.execute(params![record, made])?;
    }
    Ok(())
}

/// The exchanges holding any of `records`.
fn holding(conn: &Connection, records: &BTreeSet<String>) -> anyhow::Result<BTreeSet<i64>> {
    let mut out = BTreeSet::new();
    if records.is_empty() {
        return Ok(out);
    }
    let mut st = conn.prepare("SELECT exchange, record FROM records")?;
    let mut rows = st.query([])?;
    while let Some(row) = rows.next()? {
        if records.contains(&row.get::<_, String>(1)?) {
            out.insert(row.get(0)?);
        }
    }
    Ok(out)
}

/// The ids of the exchanges `which` and `gone` name, and what taking them would come to.
fn matching(
    conn: &Connection,
    which: &Which,
    gone: &BTreeSet<String>,
) -> anyhow::Result<(Vec<i64>, Deleted)> {
    let copied = holding(conn, gone)?;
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
            Which::Days { from, to, folders } => {
                let first = day_of(Timestamp::from_millisecond(at)?);
                let last = day_of(Timestamp::from_millisecond(until)?);
                // Any of its words said in those days.
                first <= *to
                    && last >= *from
                    && (folders.is_empty()
                        || folders
                            .iter()
                            .any(|f| under(cwd.as_deref().unwrap_or_default(), f)))
            }
        };
        if named || copied.contains(&id) {
            ids.push(id);
            sessions.insert(session);
            // Every session it was said in, so a copy's delete names the one it copied.
            let mut under = conn.prepare_cached("SELECT session FROM seen WHERE exchange = ?1")?;
            for seen in under.query_map([id], |r| r.get(0))? {
                sessions.insert(seen?);
            }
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

/// Every removal: the exchanges, and the names of the sessions they were said in, which may have
/// been made from what goes. A later read names them again unless it refuses something.
fn remove(conn: &Connection, ids: &[i64]) -> anyhow::Result<usize> {
    let mut named = conn.prepare(
        "DELETE FROM titles WHERE session IN (
             SELECT seen.session FROM seen JOIN exchanges e ON e.id = seen.exchange
             WHERE e.id = ?1 AND e.agent = 0)",
    )?;
    let mut st = conn.prepare("DELETE FROM exchanges WHERE id = ?1")?;
    for id in ids {
        named.execute([id])?;
        st.execute([id])?;
    }
    Ok(ids.len())
}

/// Folds the log into the store and empties it; false when another connection kept it.
fn clear_log(conn: &Connection) -> anyhow::Result<bool> {
    let busy: i64 = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
    Ok(busy == 0)
}
