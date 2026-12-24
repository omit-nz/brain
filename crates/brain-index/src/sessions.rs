//! What was said in past sessions. The words are in `cache.db`, apart from notes; what keeps a
//! session from being read is in `brain.db`, with a copy beside the words. What a person deletes
//! stays deleted: nothing of it is left in a file or its log, and a tombstone keeps it from
//! being read again.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Context as _;
use brain_note::holds_secret;
use brain_platform::fs::{self, Privacy, wait_at_gate, write_atomic};
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp, ToSpan as _};
use ll_core::scoring::fts_escape_or;
use rusqlite::types::Value;
use rusqlite::{
    Connection, OptionalExtension, Transaction, TransactionBehavior, params, params_from_iter,
};
use uuid::Uuid;

pub use crate::db::Newer;
use crate::db::{forget_wal, log_owed};
use crate::reindex::abort_at;
use crate::rerank::{Reranker, best_first};
use crate::search::passage;
use crate::search::{every_word, is_topic};
use crate::{RERANK_FLOOR, copies, db, files, fold, scrub, store};

/// The session steps of brain 0.9.0's own file, frozen as that release shipped them.
pub const LEGACY_SESSIONS_MIGRATIONS: &db::Migrations = &db::Migrations {
    namespace: "sessions",
    steps: &[
        (
            "0001_sessions",
            include_str!("../migrations/sessions/0001_sessions.sql"),
        ),
        (
            "0002_typed",
            include_str!("../migrations/sessions/0002_typed.sql"),
        ),
    ],
};

/// The sessions namespace of `files::BRAIN`: the switch, and what keeps a session from being read.
pub const BRAIN_SESSIONS_MIGRATIONS: &db::Migrations = &db::Migrations {
    namespace: "sessions",
    steps: &[(
        "0001_sessions_truth",
        include_str!("../migrations/brain_sessions/0001_sessions_truth.sql"),
    )],
};

/// The sessions namespace of `files::CACHE`: what was said, its word index, and a copy of what
/// keeps a session from being read.
pub const CACHE_SESSIONS_MIGRATIONS: &db::Migrations = &db::Migrations {
    namespace: "sessions_cache",
    steps: &[
        (
            "0001_sessions_cache",
            include_str!("../migrations/cache_sessions/0001_sessions_cache.sql"),
        ),
        (
            "0002_sessions_resets",
            include_str!("../migrations/cache_sessions/0002_sessions_resets.sql"),
        ),
    ],
};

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
    /// `brain.db`: the switch, and what keeps a session from being read.
    truth: Connection,
    /// `cache.db`: the words.
    conn: Connection,
    data: PathBuf,
    now: Timestamp,
}

/// Ranks the top `JUDGED` exchange ids first without carrying full text through the sort, then
/// joins `session_exchanges` and looks up each session's fallback title only for those cut rows.
const SEARCH_SQL: &str = "WITH top AS MATERIALIZED (
     SELECT e.id, bm25(session_exchanges_fts) AS r, e.at
     FROM session_exchanges_fts
     JOIN session_exchanges e ON e.id = session_exchanges_fts.rowid
     WHERE session_exchanges_fts MATCH ?1 AND e.session IS NOT ?3
     ORDER BY r, e.at DESC LIMIT ?2
 )
 SELECT e.session, e.cwd,
        ifnull(t.title, (SELECT f.title FROM session_exchanges f
                         WHERE f.session = e.session AND f.title IS NOT NULL
                         ORDER BY f.at LIMIT 1)),
        e.at, e.agent, e.text, e.id
 FROM top
 JOIN session_exchanges e ON e.id = top.id
 LEFT JOIN session_titles t ON t.session = e.session
 ORDER BY top.r, top.at DESC";

/// A folder's sessions, each by its newest exchange, for a question that names the work the folder is named for.
const FOLDER_SQL: &str = "SELECT e.session, e.cwd,
        ifnull(t.title, (SELECT f.title FROM session_exchanges f
                         WHERE f.session = e.session AND f.title IS NOT NULL
                         ORDER BY f.at LIMIT 1)),
        max(e.at), e.agent, e.text, e.id
 FROM session_exchanges e
 LEFT JOIN session_titles t ON t.session = e.session
 WHERE e.cwd = ?1 AND e.session IS NOT ?2
 GROUP BY e.session
 ORDER BY max(e.at) DESC
 LIMIT ?3";

/// How many sessions working in a named folder join the judging, newest first.
const JUDGED_BY_FOLDER: usize = 10;

/// Checks only the judged exchanges for holding every topic word, using FTS5 rowid lookup.
const HOLDING_SQL: &str = "SELECT rowid FROM session_exchanges_fts
 WHERE session_exchanges_fts MATCH ?1
   AND rowid IN (SELECT value FROM json_each(?2))";

/// Whether `query` holds every word of the name of the folder `cwd`, matched as the index matches
/// words. A folder named in one word is a common word (`crates`, `kiln`, home, the temp folder),
/// not the name of a piece of work, and a repository's main checkout (a `.git` folder where a
/// worktree holds a `.git` file) names nothing: every session there would match.
fn names_folder(asked: &crate::search::Held, cwd: &str) -> anyhow::Result<bool> {
    let cwd = Path::new(cwd);
    let Some(name) = cwd.file_name() else {
        return Ok(false);
    };
    Ok(every_word(&name.to_string_lossy().replace(['-', '_'], " "))
        .filter(|every| every.split_whitespace().count() > 1)
        .map(|every| asked.matches(&every))
        .transpose()?
        == Some(true)
        && !cwd.join(".git").is_dir())
}

impl Sessions {
    /// The store in `data`, which only a writer's start makes: before that it is
    /// `crate::store::Updating`. Opened by another `version` of brain, whose rule may know more keys, it
    /// first drops what now looks like holding one.
    pub fn open(data: &Path, now: Timestamp, version: &str) -> anyhow::Result<Sessions> {
        let mut sessions = Sessions {
            truth: truth(data)?,
            conn: cache(data)?,
            data: data.to_path_buf(),
            now,
        };
        if meta(&sessions.truth, "brain")?.as_deref() != Some(version) {
            sessions.scrub(version)?;
        }
        // Nothing is read over a fence a run cut short never got beside the words.
        if !marked(&sessions.conn)? || mirror_owed(data) {
            sessions.reconcile()?;
        }
        Ok(sessions)
    }

    /// `open`, for a store the person may never have switched on: `None` until they have answered.
    pub fn open_existing(
        data: &Path,
        now: Timestamp,
        version: &str,
    ) -> anyhow::Result<Option<Sessions>> {
        match recorded(data)? {
            Some(Settings {
                switch: Some(_), ..
            }) => Sessions::open(data, now, version).map(Some),
            _ => Ok(None),
        }
    }

    /// Where the person last typed in the `within_ms` up to `at_ms`, both ends included.
    pub fn typed_before(&self, at_ms: i64, within_ms: i64) -> anyhow::Result<Option<Typed>> {
        Ok(self
            .conn
            .query_row(
                "SELECT cwd, branch FROM session_exchanges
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
        let ids = ids_where(&tx, "SELECT id, text FROM session_exchanges", holds_secret)?;
        let mut removed = remove(&tx, "session_", &ids)?;
        let titled = ids_where(
            &tx,
            "SELECT id, ifnull(title, '') FROM session_exchanges",
            holds_secret,
        )?;
        for id in titled {
            removed += tx.execute(
                "UPDATE session_exchanges SET title = NULL WHERE id = ?1",
                [id],
            )?;
        }
        let titles = {
            let mut st = tx.prepare("SELECT session, title FROM session_titles")?;
            let rows =
                st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        for (session, title) in titles {
            if holds_secret(&title) {
                removed +=
                    tx.execute("DELETE FROM session_titles WHERE session = ?1", [session])?;
            }
        }
        tx.commit()?;
        set_meta(&self.truth, "brain", version)?;
        if removed > 0 {
            forget_wal(&self.conn, "main")?;
        }
        Ok(())
    }

    pub fn settings(&self) -> anyhow::Result<Settings> {
        settings(&self.truth)
    }

    pub fn set_switch(&mut self, switch: Switch) -> anyhow::Result<()> {
        let value = match switch {
            Switch::On => "on",
            Switch::Off => "off",
        };
        self.fence(|tx| set_meta(tx, "switch", value))?;
        Ok(())
    }

    pub fn set_paused(&mut self, paused: bool) -> anyhow::Result<()> {
        self.fence(|tx| set_meta(tx, "paused", flag(paused)))?;
        Ok(())
    }

    pub fn set_days(&mut self, days: u16) -> anyhow::Result<()> {
        let (least, most) = DAYS_ALLOWED;
        set_meta(&self.truth, "days", &days.clamp(least, most).to_string())
    }

    /// Unticking drops what agents said, from the words and every kept store.
    pub fn set_agents(&mut self, agents: bool) -> anyhow::Result<Removed> {
        self.fence(|tx| set_meta(tx, "agents", flag(agents)))
    }

    /// Setup's no. Where what agents said was never on, here or in an earlier release, there is
    /// nothing to drop and no off to record: the switch was never said and no store holds a word
    /// of an agent's. Where that cannot be told, the off is recorded, as it is for a switch off.
    pub fn refuse_agents(&mut self) -> anyhow::Result<Removed> {
        if meta(&self.truth, "agents")?.is_none()
            && matches!(holds_agent_words(&self.conn, &self.data), Ok(false))
        {
            return Ok(Removed::default());
        }
        self.set_agents(false)
    }

    /// Every change to what keeps a session from being read. `brain.db`'s write lock is had
    /// before the copy beside the words is marked incomplete, so no reconcile marks it again
    /// over the fences as they stood, and a cut after the commit leaves it marked incomplete.
    fn fence(
        &mut self,
        change: impl FnOnce(&Connection) -> anyhow::Result<()>,
    ) -> anyhow::Result<Removed> {
        let tx = write(&mut self.truth)?;
        unmark(&self.conn)?;
        change(&tx)?;
        tx.commit()?;
        abort_at("fence-committed");
        self.reconcile()
    }

    /// Looks over every exchange and kept store again, whatever the mark says: a writer's start
    /// does, for a fence that reached `brain.db` some other way.
    pub(crate) fn recheck(&mut self) -> anyhow::Result<()> {
        self.fence(|_| Ok(()))?;
        Ok(())
    }

    /// Brings `cache.db` to what `brain.db` says: its copy of the fences and, when that copy is
    /// marked incomplete, nothing they keep out, here or in a store set aside or archived. A kept
    /// file that cannot be scrubbed is said and leaves the mark off, so it is tried again.
    pub fn reconcile(&mut self) -> anyhow::Result<Removed> {
        // Held throughout, so what is mirrored is what stands when it is marked.
        let truth = write(&mut self.truth)?;
        let owed = !marked(&self.conn)? || mirror_owed(&self.data);
        let exchanges = mirror(&mut self.conn, &truth, owed)?;
        let mut log_kept = false;
        if owed {
            log_kept = !forget_wal(&self.conn, "main")?;
            // A note stays until the kept files are done, so the next pass is owed again.
            match scrub::tell(scrub_kept(&self.data, &truth), &truth, "main") {
                Ok(_) => {
                    mark(&self.conn)?;
                    mirror_written(&self.data);
                }
                Err(e) => eprintln!("brain: {e:#}; it tries again at its next pass"),
            }
        }
        truth.commit()?;
        Ok(Removed {
            exchanges,
            log_kept,
        })
    }

    /// Moves the words to a store of their own at `aside` and switches reading off; what was
    /// deleted or left out stays.
    pub fn set_aside(&mut self, aside: &Path) -> anyhow::Result<()> {
        drop(db::open(
            aside,
            CACHE_SESSIONS_MIGRATIONS,
            db::Durability::Full,
        )?);
        let now = self.now.as_millisecond();
        // With reading off, the reset is recorded: no copy of an earlier release's words may
        // give back what is moved here.
        self.fence(|tx| {
            set_meta(tx, "switch", "off")?;
            set_meta(tx, &format!("reset:{now}"), &now.to_string())
        })?;
        db::attach(&self.conn, aside, "aside", CACHE_SESSIONS_MIGRATIONS)?;
        // Two files are not committed as one: the copy is kept before the words are taken, and
        // a run cut between copies over what it already has.
        let tx = write(&mut self.conn)?;
        for table in WORDS {
            tx.execute(
                &format!("INSERT OR IGNORE INTO aside.{table} SELECT * FROM main.{table}"),
                [],
            )?;
        }
        tx.commit()?;
        abort_at("set-aside-copied");
        let tx = write(&mut self.conn)?;
        for table in WORDS.iter().rev() {
            tx.execute(&format!("DELETE FROM main.{table}"), [])?;
        }
        tx.commit()?;
        self.conn.execute("DETACH DATABASE aside", [])?;
        forget_wal(&self.conn, "main")?;
        Ok(())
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
        // Held until the words are in, so no command changes what keeps them out meanwhile.
        // Had before `cache.db`'s, as every change to a fence has them.
        let truth = write(&mut self.truth)?;
        let tx = write(&mut self.conn)?;
        let settings = settings(&truth)?;
        if settings.switch != Some(Switch::On) || settings.paused || settings.agents != read.agents
        {
            return Ok(Taken::Off);
        }
        let refusals = Refusals::load(&truth, oldest(now, settings.days)?)?;
        let (mut stored, mut refused) = (0, 0);
        // A name this file gives a session may be made from words refused here.
        let mut unnamed = BTreeSet::new();
        for exchange in &read.exchanges {
            if refusals.refuse(&truth, exchange)? {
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
                "INSERT INTO session_titles(session, title, rank)
                 SELECT ?1, ?2, ?3
                 WHERE EXISTS (SELECT 1 FROM session_exchanges WHERE session = ?1 AND agent = 0)
                 ON CONFLICT(session) DO UPDATE SET title = excluded.title, rank = excluded.rank
                 WHERE excluded.rank >= session_titles.rank",
                params![session, title, rank],
            )?;
        }
        tx.execute(
            "INSERT INTO session_reads(file, size, mtime_ns, withheld) VALUES (?1, ?2, ?3, ?4)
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
                    (SELECT ifnull(sum(withheld), 0) FROM session_reads)
             FROM session_exchanges",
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
        state(
            &self.conn,
            "SELECT size, mtime_ns FROM session_reads WHERE file = ?1",
            file,
        )
    }

    /// Every file is read again: marks are kept by file and a skip is a folder, so what a change
    /// of choice lets in cannot be told apart.
    pub fn forget_reads(&mut self) -> anyhow::Result<()> {
        self.conn.execute("DELETE FROM session_reads", [])?;
        Ok(())
    }

    /// The exchanges that answer `query`, best first: those sharing a word, judged by the
    /// cross-encoder when a `reranker` is given. As in a search of notes, a query that names a topic also
    /// keeps the judged exchanges holding every word of it that names something. The session
    /// named `asking` is left out: what it is asking now is no answer to it.
    pub fn search(
        &self,
        query: &str,
        limit: usize,
        reranker: Option<&dyn Reranker>,
        asking: Option<&str>,
    ) -> anyhow::Result<Vec<Hit>> {
        // SQLite reads a NUL as the end of a string, so it parts words as a space does.
        let query = &query.replace('\0', " ");
        let words = fts_escape_or(query);
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let mut st = self.conn.prepare(SEARCH_SQL)?;
        let rows = st.query_map(params![words, JUDGED as i64, asking], |r| {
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
                r.get::<_, i64>(6)?,
            ))
        })?;
        let mut hits = Vec::new();
        let mut ids = Vec::new();
        for row in rows {
            let (mut hit, at, id) = row?;
            ids.push(id);
            hit.at = Timestamp::from_millisecond(at)?;
            hits.push(hit);
        }
        let judged_by_word = hits.len();
        let mut worked_ids = HashSet::new();
        if reranker.is_some() {
            for (hit, id) in self.worked_in(query, asking)? {
                worked_ids.insert(id);
                if !ids.contains(&id) {
                    ids.push(id);
                    hits.push(hit);
                }
            }
        }
        if let Some(reranker) = reranker.filter(|_| !hits.is_empty()) {
            let docs: Vec<String> = hits
                .iter()
                .map(|h| passage(h.title.as_deref().unwrap_or_default(), &h.text))
                .collect();
            let order = best_first(reranker.score(query, &docs)?);
            let holding = match every_word(query).filter(|_| is_topic(query)) {
                Some(every) => self
                    .conn
                    .prepare(HOLDING_SQL)?
                    .query_map(params![every, serde_json::to_string(&ids)?], |r| r.get(0))?
                    .collect::<Result<HashSet<i64>, _>>()?,
                None => HashSet::new(),
            };
            // A cross-encoder that scored nothing leaves the word order, unjudged.
            if !order.is_empty() {
                let mut found: Vec<Option<Hit>> = hits.into_iter().map(Some).collect();
                let mut scored = |&(at, score): &(usize, f64)| {
                    found[at].take().map(|mut h| {
                        h.score = Some(score as f32);
                        h
                    })
                };
                let (said, worked): (Vec<_>, Vec<_>) = order
                    .iter()
                    .filter(|&&(at, score)| {
                        score >= RERANK_FLOOR
                            || holding.contains(&ids[at])
                            || worked_ids.contains(&ids[at])
                    })
                    .partition(|&&(at, score)| score >= RERANK_FLOOR || holding.contains(&ids[at]));
                // A session is listed once, by what answers best.
                let mut answering = HashSet::new();
                hits = said
                    .iter()
                    .filter_map(&mut scored)
                    .filter(|h| answering.insert(h.session.clone()))
                    .collect();
                // What only its folder keeps comes after what was judged to answer, newest first.
                let mut kept: Vec<Hit> = worked
                    .iter()
                    .filter_map(&mut scored)
                    .filter(|h| !answering.contains(&h.session))
                    .collect();
                kept.sort_by_key(|h| std::cmp::Reverse(h.at));
                hits.extend(kept);
            } else {
                hits.truncate(judged_by_word);
            }
        }
        hits.truncate(limit);
        Ok(hits)
    }

    /// The newest exchange of up to `JUDGED_BY_FOLDER` sessions, newest first, working in a folder
    /// whose name `query` holds whole: asking who works on something asks about the sessions in
    /// the folder named for it, whatever was said in them.
    fn worked_in(&self, query: &str, asking: Option<&str>) -> anyhow::Result<Vec<(Hit, i64)>> {
        let mut st = self.conn.prepare(FOLDER_SQL)?;
        let cwds = self
            .conn
            .prepare("SELECT DISTINCT cwd FROM session_exchanges WHERE cwd IS NOT NULL")?
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let mut newest: HashMap<String, (Hit, i64)> = HashMap::new();
        let asked = crate::search::Held::new(query)?;
        for cwd in cwds {
            if !names_folder(&asked, &cwd)? {
                continue;
            }
            let rows = st.query_map(params![cwd, asking, JUDGED_BY_FOLDER as i64], |r| {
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
                    r.get::<_, i64>(6)?,
                ))
            })?;
            for row in rows {
                let (mut hit, at, id) = row?;
                hit.at = Timestamp::from_millisecond(at)?;
                // A session in two named folders is kept by its newest exchange, the later id on a tie.
                let key = (hit.at, id);
                if newest
                    .get(&hit.session)
                    .is_none_or(|(old, old_id)| key > (old.at, *old_id))
                {
                    newest.insert(hit.session.clone(), (hit, id));
                }
            }
        }
        let mut found: Vec<(Hit, i64)> = newest.into_values().collect();
        found.sort_by_key(|(hit, id)| std::cmp::Reverse((hit.at, *id)));
        found.truncate(JUDGED_BY_FOLDER);
        Ok(found)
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
        let (ids, mut deleted) = matching(&self.conn, which, gone)?;
        let mut records = gone.clone();
        let mut held = self
            .conn
            .prepare("SELECT record FROM session_records WHERE exchange = ?1")?;
        for id in ids {
            for record in held.query_map([id], |r| r.get(0))? {
                records.insert(record?);
            }
        }
        drop(held);
        // A copy held only in a kept store is refused and scrubbed by its records too.
        if let Which::Session(session) = which {
            // Once the scrub has run there is nothing left to learn them from.
            kept_records(&self.data, session, &mut records).context(
                "nothing was deleted, because brain could not read something it keeps: close \
                     whatever has it open, or let your account read it, then run this again. If it \
                     still cannot be read, move it and any -wal, -shm or -journal beside it out of \
                     brain's data folder and keep them; brain then deletes from the rest and leaves \
                     those as they are, so they may still hold what was said in this session, and \
                     so may a copy only they tell of",
            )?;
        }
        let made = now.as_millisecond();
        let removed = self.fence(|tx| {
            refuse_records(tx, &records, made)?;
            match which {
                Which::Session(session) => {
                    tx.execute(
                        "INSERT OR IGNORE INTO session_tombstones(kind, value, made)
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
                            "INSERT OR IGNORE INTO session_tombstones(kind, value, last, folder, made)
                             VALUES ('days', ?1, ?2, ?3, ?4)",
                            params![from.to_string(), to.to_string(), folder, made],
                        )?;
                    }
                }
            };
            Ok(())
        })?;
        deleted.log_kept = removed.log_kept;
        Ok(deleted)
    }

    /// The sessions a person deleted.
    pub fn deleted_sessions(&self) -> anyhow::Result<BTreeSet<String>> {
        let mut st = self
            .truth
            .prepare("SELECT value FROM session_tombstones WHERE kind = 'session'")?;
        let rows = st.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The size and time a deleted session's `file` had when its record ids were last taken.
    pub fn buried(&self, file: &Path) -> anyhow::Result<Option<(u64, i64)>> {
        state(
            &self.truth,
            "SELECT size, mtime_ns FROM session_buried WHERE file = ?1",
            file,
        )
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
        self.fence(|tx| {
            refuse_records(tx, records, now.as_millisecond())?;
            tx.execute(
                "INSERT INTO session_buried(file, size, mtime_ns) VALUES (?1, ?2, ?3)
                 ON CONFLICT(file) DO UPDATE SET size = excluded.size, mtime_ns = excluded.mtime_ns",
                params![key(file), state.0 as i64, state.1],
            )?;
            Ok(())
        })?;
        Ok(())
    }

    /// Drops what is older than the window, and says how many.
    pub fn prune(&mut self, now: Timestamp) -> anyhow::Result<usize> {
        let oldest = oldest(now, self.settings()?.days)?.as_millisecond();
        // A removal empties the log even when it finds nothing, for a delete run again: a pass
        // with nothing old has only a log an earlier removal still owes.
        let any: bool = self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM session_exchanges WHERE at < ?1)",
            [oldest],
            |r| r.get(0),
        )?;
        if !any {
            if log_owed(&self.conn, "main")? {
                forget_wal(&self.conn, "main")?;
            }
            return Ok(0);
        }
        let removed = self.removal(|tx| {
            ids(
                tx,
                "SELECT id FROM session_exchanges WHERE at < ?1",
                [oldest],
            )
        })?;
        Ok(removed.exchanges)
    }

    /// Leaves `folder` and everything under it out from now on, and drops what it already gave.
    pub fn skip(&mut self, folder: &Path) -> anyhow::Result<Removed> {
        self.fence(|tx| {
            tx.execute(
                "INSERT OR IGNORE INTO session_skips(folder) VALUES (?1)",
                [key(folder)],
            )?;
            Ok(())
        })
    }

    pub fn unskip(&mut self, folder: &Path) -> anyhow::Result<()> {
        self.fence(|tx| {
            tx.execute("DELETE FROM session_skips WHERE folder = ?1", [key(folder)])?;
            Ok(())
        })?;
        self.forget_reads()
    }

    /// The folders left out.
    pub fn skipped(&self) -> anyhow::Result<Vec<PathBuf>> {
        skips(&self.truth)
    }

    /// Takes out the exchanges `chosen` names in one transaction, leaving no bytes of them.
    fn removal(
        &mut self,
        chosen: impl FnOnce(&Connection) -> anyhow::Result<Vec<i64>>,
    ) -> anyhow::Result<Removed> {
        let tx = write(&mut self.conn)?;
        let ids = chosen(&tx)?;
        let exchanges = remove(&tx, "session_", &ids)?;
        tx.commit()?;
        let log_kept = !forget_wal(&self.conn, "main")?;
        Ok(Removed {
            exchanges,
            log_kept,
        })
    }
}

/// The names the word tables of a kept store have had.
const PREFIXES: [&str; 2] = ["session_", ""];

/// Whether a word an agent said is held, in `cache` or in a store set aside or archived.
fn holds_agent_words(cache: &Connection, data: &Path) -> anyhow::Result<bool> {
    let held = |conn: &Connection| -> rusqlite::Result<bool> {
        for prefix in PREFIXES {
            if !db::has_table(conn, &format!("{prefix}exchanges"))? {
                continue;
            }
            let sql =
                format!("SELECT EXISTS(SELECT 1 FROM {prefix}exchanges NOT INDEXED WHERE agent)");
            if conn.query_row(&sql, [], |r| r.get(0))? {
                return Ok(true);
            }
        }
        Ok(false)
    };
    Ok(held(cache)? || scrub::any_target(data, held)?)
}

/// Takes what `truth` fences out of the stores set aside and archived.
fn scrub_kept(data: &Path, truth: &Connection) -> anyhow::Result<scrub::ScrubOutcome> {
    let refusals = Refusals::load(truth, Timestamp::MIN)?;
    if refusals.none(truth)? {
        return Ok(Default::default());
    }
    scrub::in_every_target(data, |conn| {
        let mut removed = 0;
        for prefix in PREFIXES {
            if db::has_table(conn, &format!("{prefix}exchanges"))? {
                removed += refusals.take_out(conn, truth, prefix)?;
            }
        }
        Ok(removed)
    })
}

/// Takes what `truth` fences out of the word tables of `conn` whose names start `prefix`, and
/// says how many exchanges went.
pub(crate) fn take_out(
    conn: &Connection,
    truth: &Connection,
    prefix: &str,
) -> anyhow::Result<usize> {
    Ok(Refusals::load(truth, Timestamp::MIN)?.take_out(conn, truth, prefix)?)
}

/// `take_out`, for a copy of an earlier release's words about to be added to `cache.db`: what was
/// said before a reset was moved aside, and its files are to be read again, not taken as read.
pub(crate) fn take_out_of_copy(conn: &Connection, truth: &Connection) -> anyhow::Result<()> {
    take_out(conn, truth, "")?;
    let reset: Option<i64> = truth.query_row(
        "SELECT max(CAST(value AS INTEGER)) FROM session_meta WHERE key LIKE 'reset:%'",
        [],
        |r| r.get(0),
    )?;
    if let Some(reset) = reset {
        let before = ids(conn, "SELECT id FROM exchanges WHERE at <= ?1", [reset])?;
        remove(conn, "", &before)?;
        conn.execute("DELETE FROM reads", [])?;
    }
    Ok(())
}

/// The stores a `brain transcripts reset` on a release before `brain.db` moved words to, by name,
/// with the day in it: that release recorded the reset nowhere else. This release's `reset` takes
/// the same names, has its `reset:` fence, and is told apart by its tables.
/// Those it finds to be damaged are named in `unread`: no release can be told of them.
fn earlier_resets(data: &Path, unread: &mut Vec<String>) -> anyhow::Result<Vec<Reset>> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(data)? {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let Some(day) = set_aside_day(&name) else {
            continue;
        };
        // A link is nobody's store, as for a scrub.
        if !entry.file_type()?.is_file() {
            continue;
        }
        let path = entry.path();
        // Owner-only before the look, as a start makes the other stores: SQLite makes a log in
        // its file's mode. A link, or a file this user does not own, is left as it is, and a
        // mark that then cannot be written stops below.
        for end in ["", "-wal", "-shm", "-journal"] {
            let _ = fs::tighten_private_file(&data.join(format!("{name}{end}")));
        }
        let earlier = db::open_read_only(&path).and_then(|conn| match conn {
            Some(conn) => Ok(db::has_table(&conn, "exchanges")?),
            None => Ok(false),
        });
        match earlier {
            Ok(true) => found.push(Reset {
                store: format!(
                    "{name}:{}",
                    mark_of(&path).with_context(|| unread_stops(&name))?
                ),
                day,
            }),
            Ok(false) => {}
            Err(_) if copies::unreadable(&path) => {
                eprintln!("brain: {}", not_taken_for_a_reset(&name));
                unread.push(name);
            }
            Err(e) => return Err(e).with_context(|| unread_stops(&name)),
        }
    }
    Ok(found)
}

fn unread_stops(name: &str) -> String {
    format!(
        "reading {name}, which brain has to read and mark to tell whether a reset on an earlier \
         release left it: close whatever has it open and let your account read and write it, or \
         move it out of the data folder and keep it, then run `brain transcripts reset` if you \
         made one"
    )
}

/// The mark brain keeps in a set aside store, written the first time it is seen: a copy of the
/// file carries it, and a later store under its name has none.
fn mark_of(path: &Path) -> anyhow::Result<String> {
    // An earlier release's store keeps its own `meta`, not `session_meta`.
    const READ: &str = "SELECT value FROM meta WHERE key = 'reset_mark'";
    let conn = db::open_copy(path)?;
    let read = || conn.query_row(READ, [], |r| r.get(0)).optional();
    if let Some(mark) = read()? {
        return Ok(mark);
    }
    conn.execute(
        "INSERT OR IGNORE INTO meta(key, value) VALUES ('reset_mark', lower(hex(randomblob(16))))",
        [],
    )?;
    read()?.context("the mark just written is not there")
}

/// A store a reset on an earlier release moved the words to.
struct Reset {
    /// Its name and its mark.
    store: String,
    day: Date,
}

fn not_taken_for_a_reset(name: &str) -> String {
    format!(
        "{name} cannot be read, so it is not taken for a reset made on an earlier release; if you \
         made one, run `brain transcripts reset` again"
    )
}

/// Where the words a reset on `day` moved aside end, in milliseconds: the whole day, and one more
/// for a time zone that moved since.
fn reset_end(day: Date) -> anyhow::Result<i64> {
    let end = day.checked_add(2.days())?.to_zoned(TimeZone::system())?;
    Ok(end.timestamp().as_millisecond())
}

/// Takes from `cache.db`'s words those said before `end`, and marks every session file unread.
fn take_out_before(conn: &Connection, end: i64) -> anyhow::Result<()> {
    let before = ids(
        conn,
        "SELECT id FROM session_exchanges WHERE at < ?1",
        [end],
    )?;
    remove(conn, "session_", &before)?;
    conn.execute("DELETE FROM session_reads", [])?;
    Ok(())
}

/// Takes from the words in `cache`, a `cache.db`, what a reset on an earlier release moved aside,
/// once for each store it left: the note of that is kept beside the words, so it lasts as long
/// as they do, through a rebuild and a coming forward.
fn take_out_unnoted(cache: &Connection, resets: &[Reset]) -> anyhow::Result<()> {
    let mut last = None;
    for reset in resets {
        let new = cache.execute(
            "INSERT OR IGNORE INTO session_resets(store) VALUES (?1)",
            [&reset.store],
        )?;
        if new > 0 {
            last = last.max(Some(reset.day));
        }
    }
    if let Some(day) = last {
        take_out_before(cache, reset_end(day)?)?;
    }
    Ok(())
}

/// `take_out_unnoted`, for the words `cache.db` carried over into the one being built.
pub(crate) fn take_out_reset_aside(conn: &Connection, data: &Path) -> anyhow::Result<()> {
    take_out_unnoted(conn, &earlier_resets(data, &mut Vec::new())?)
}

/// Run by the fold, which `brain` is the transaction of. In a folder already `upgraded`, where an
/// earlier release ran again and only this one was started, takes from `cache.db` what a reset
/// there moved aside. In one not yet upgraded `take_out_reset_aside` answers, in the `cache.db`
/// built next. A damaged store is said, as not known to be one. Where the fold made no
/// copy of `transcripts.db`, the newest there is may be from before a reset, which is fenced.
pub(crate) fn honour_earlier_resets(
    brain: &Connection,
    data: &Path,
    upgraded: bool,
    older_copy: bool,
) -> anyhow::Result<()> {
    let mut unread = Vec::new();
    let resets = earlier_resets(data, &mut unread)?;
    for name in unread {
        let key = format!("reset_unread:{name}");
        if meta(brain, &key)?.is_none() {
            set_meta(brain, &key, "1")?;
            let said = not_taken_for_a_reset(&name);
            fold::say(brain, "main", store::LEGACY_UNREADABLE, &said)?;
        }
    }
    if older_copy && let Some(day) = resets.iter().map(|reset| reset.day).max() {
        let end = reset_end(day)?;
        set_meta(brain, &format!("reset:{end}"), &end.to_string())?;
    }
    if !upgraded || resets.is_empty() {
        return Ok(());
    }
    let cache = data.join(files::CACHE);
    // One that is no database holds no words, and is made again.
    if copies::unreadable(&cache) {
        db::clear(&cache)?;
    }
    // Made where there is none, so the note is there for a later start all the same.
    let mut conn = db::open(&cache, CACHE_SESSIONS_MIGRATIONS, db::Durability::Normal)?;
    let tx = write(&mut conn)?;
    take_out_unnoted(&tx, &resets)?;
    tx.commit()?;
    forget_wal(&conn, "main")?;
    Ok(())
}

/// The day in the name of a store a reset moved the words to.
fn set_aside_day(name: &str) -> Option<Date> {
    let name = name.strip_prefix("transcripts-set-aside-")?;
    let (day, rest) = name.strip_suffix(".db")?.split_at_checked(10)?;
    let numbered = rest.is_empty()
        || rest
            .strip_prefix('-')
            .is_some_and(|n| n.parse::<u32>().is_ok());
    day.parse().ok().filter(|_| numbered)
}

/// Adds to `records` those of every exchange a kept store saw under `session`. It only reads,
/// past every index.
fn kept_records(data: &Path, session: &str, records: &mut BTreeSet<String>) -> anyhow::Result<()> {
    scrub::read_every_target(data, |conn| {
        for prefix in PREFIXES {
            if !db::has_table(conn, &format!("{prefix}seen"))? {
                continue;
            }
            let mut st = conn.prepare(&format!(
                "SELECT r.record FROM {prefix}records AS r NOT INDEXED
                 JOIN {prefix}seen AS s NOT INDEXED ON s.exchange = r.exchange
                 WHERE s.session = ?1"
            ))?;
            for record in st.query_map([session], |r| r.get(0))? {
                records.insert(record?);
            }
        }
        Ok(())
    })
}

/// The word tables of `cache.db`, each before those that refer to it.
const WORDS: [&str; 5] = [
    "session_exchanges",
    "session_records",
    "session_seen",
    "session_titles",
    "session_reads",
];

/// Copies the words of the `cache.db` at `old` into `new`, a cache being built in its place.
pub(crate) fn carry(new: &Connection, old: &Path) -> anyhow::Result<()> {
    db::attach(new, old, "old", CACHE_SESSIONS_MIGRATIONS)?;
    let tx = new.unchecked_transaction()?;
    for table in WORDS {
        tx.execute(
            &format!("INSERT INTO main.{table} SELECT * FROM old.{table}"),
            [],
        )?;
    }
    // What `take_out_unnoted` noted goes with the words.
    tx.execute(
        "INSERT INTO main.session_resets SELECT * FROM old.session_resets",
        [],
    )?;
    tx.commit()?;
    new.execute("DETACH DATABASE old", [])?;
    Ok(())
}

const BUSY: Duration = Duration::from_millis(db::BUSY_MS);

fn truth(data: &Path) -> anyhow::Result<Connection> {
    db::open_made(
        data,
        files::BRAIN,
        BRAIN_SESSIONS_MIGRATIONS,
        db::Durability::Full,
        BUSY,
    )
}

fn cache(data: &Path) -> anyhow::Result<Connection> {
    db::open_made(
        data,
        files::CACHE,
        CACHE_SESSIONS_MIGRATIONS,
        db::Durability::Normal,
        BUSY,
    )
}

/// What the person chose, `None` in a data folder no writer has made: nothing is made.
pub fn recorded(data: &Path) -> anyhow::Result<Option<Settings>> {
    if !data.join(files::BRAIN_MADE).exists() {
        return Ok(None);
    }
    Ok(Some(settings(&truth(data)?)?))
}

/// The folders left out: none in a data folder no writer has made.
pub fn skipped_in(data: &Path) -> anyhow::Result<Vec<PathBuf>> {
    if !data.join(files::BRAIN_MADE).exists() {
        return Ok(Vec::new());
    }
    skips(&truth(data)?)
}

/// How long a recorder's no waits for the copy beside the words, which the next pass writes
/// whatever becomes of this try.
const DOOR_BUSY: Duration = Duration::from_millis(100);

/// Runs `change`, a change to `brain.db` of who may be recorded, and copies it beside the words.
/// The copy never stops the change: a `cache.db` that is locked, unreadable or not made is left
/// to the next reconcile. A change takes no words out, so it marks the copy complete only when it
/// found it so.
pub(crate) fn fenced<T>(
    data: &Path,
    truth: &Connection,
    change: impl FnOnce(&Connection) -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    let tx = Transaction::new_unchecked(truth, TransactionBehavior::Immediate)?;
    let cache = db::open_made(
        data,
        files::CACHE,
        CACHE_SESSIONS_MIGRATIONS,
        db::Durability::Normal,
        DOOR_BUSY,
    )
    .ok();
    // A token in the mark's place reads as incomplete, and any later change to a fence takes it
    // away, so the mark is never put back over one.
    let token = Uuid::now_v7().to_string();
    // A copy already owed has work waiting that this change did not do, so it neither takes the
    // mark nor clears the note.
    let owed = mirror_owed(data);
    let mine = !owed
        && cache.as_ref().is_some_and(|c| {
            c.execute(
                "UPDATE fence_meta SET value = ?2 WHERE key = ?1 AND value = '1'",
                [MARK, &token],
            )
            .is_ok_and(|changed| changed > 0)
        });
    owe_mirror(data);
    let out = change(&tx)?;
    tx.commit()?;
    wait_at_gate("BRAIN_TEST_FENCED_COMMITTED_GATE");
    if let Some(mut cache) = cache {
        let copied = Transaction::new_unchecked(truth, TransactionBehavior::Immediate)
            .map_err(anyhow::Error::from)
            .and_then(|truth| {
                mirror(&mut cache, &truth, false)?;
                if mine {
                    cache.execute(
                        "UPDATE fence_meta SET value = '1' WHERE key = ?1 AND value = ?2",
                        [MARK, &token],
                    )?;
                }
                if !owed {
                    mirror_written(data);
                }
                Ok(())
            });
        if let Err(e) = copied {
            eprintln!("brain: {e:#}; the next pass copies it beside the words");
        }
    }
    Ok(out)
}

/// Left before `brain.db`'s fences change and taken away once the copy beside the words is
/// written. That copy's mark is in `cache.db`, which may be locked or not open just then, and
/// would go on saying the copy is whole. A change is never refused for want of this note. It
/// survives a cut process, not a cut power: the folder is not flushed.
pub(crate) fn owe_mirror(data: &Path) {
    let owed = Path::new(files::MIRROR_OWED);
    if let Err(e) = write_atomic(data, owed, b"", Privacy::Private) {
        eprintln!("brain: could not note that the copy beside the words is owed: {e}");
    }
}

/// A note that stays behind only makes a later loss ask more.
fn mirror_written(data: &Path) {
    let _ = fs::remove(&data.join(files::MIRROR_OWED));
}

pub(crate) fn mirror_owed(data: &Path) -> bool {
    data.join(files::MIRROR_OWED).exists()
}

const MARK: &str = "fence_mirror_complete";

pub(crate) fn marked(cache: &Connection) -> anyhow::Result<bool> {
    Ok(cache
        .query_row("SELECT value FROM fence_meta WHERE key = ?1", [MARK], |r| {
            r.get::<_, String>(0)
        })
        .optional()?
        .as_deref()
        == Some("1"))
}

fn mark(cache: &Connection) -> anyhow::Result<()> {
    cache.execute(
        "INSERT OR REPLACE INTO fence_meta(key, value) VALUES (?1, '1')",
        [MARK],
    )?;
    Ok(())
}

pub(crate) fn unmark(cache: &Connection) -> anyhow::Result<()> {
    cache.execute("DELETE FROM fence_meta WHERE key = ?1", [MARK])?;
    Ok(())
}

/// A table of `brain.db` whose rows can keep something from being read or recorded. The copy
/// beside the words and a fold both read this list, so a fence added to it reaches both.
pub(crate) struct Fence {
    pub table: &'static str,
    pub columns: &'static str,
    /// Which of its rows do; `{facts}` is the same source's `person_facts`.
    pub rows: &'static str,
    /// Its copy beside the words in `cache.db`, when it has one.
    pub mirror: Option<&'static str>,
    /// Which rows that copy holds, when not `rows`: the switch, the pause and the agents go
    /// over however they stand.
    pub mirrored: Option<&'static str>,
    /// What a row already there with its key gives way to.
    pub clash: &'static str,
    /// Whether a row names a `person`, and means nothing without them.
    pub of_a_person: bool,
}

pub(crate) const FACTS: &str = "person_facts";

/// Parents before their children.
pub(crate) const FENCES: [Fence; 9] = [
    Fence {
        table: "session_meta",
        columns: "key, value",
        rows: "(key = 'switch' AND value = 'off') OR (key = 'paused' AND value = '1') \
               OR (key = 'agents' AND value = '0') OR key LIKE 'reset:%'",
        mirror: Some("fence_meta"),
        mirrored: Some("key IN ('switch', 'paused', 'agents') OR key LIKE 'reset:%'"),
        clash: "REPLACE",
        of_a_person: false,
    },
    Fence {
        table: "session_tombstones",
        columns: "kind, value, last, folder, made",
        rows: "1",
        mirror: Some("fence_session_tombstones"),
        mirrored: None,
        clash: "IGNORE",
        of_a_person: false,
    },
    Fence {
        table: "session_skips",
        columns: "folder",
        rows: "1",
        mirror: Some("fence_session_skips"),
        mirrored: None,
        clash: "IGNORE",
        of_a_person: false,
    },
    Fence {
        table: "session_buried",
        columns: "file, size, mtime_ns",
        rows: "1",
        mirror: Some("fence_session_buried"),
        mirrored: None,
        clash: "IGNORE",
        of_a_person: false,
    },
    Fence {
        table: "people",
        columns: "id, display_name, kind, made_by, created_at",
        rows: "id IN (SELECT person FROM {facts} WHERE state = 'declined')",
        mirror: Some("fence_declined_people"),
        mirrored: None,
        clash: "IGNORE",
        of_a_person: false,
    },
    Fence {
        table: "person_names",
        columns: "id, person, name, folded, origin",
        rows: "person IN (SELECT person FROM {facts} WHERE state = 'declined')",
        mirror: Some("fence_declined_person_names"),
        mirrored: None,
        clash: "IGNORE",
        of_a_person: true,
    },
    Fence {
        table: FACTS,
        columns: "id, person, scope, source, state, at, evidence_key",
        rows: "state = 'declined'",
        mirror: Some("fence_declined_person_facts"),
        mirrored: None,
        clash: "IGNORE",
        of_a_person: true,
    },
    Fence {
        table: "settings",
        columns: "key, value",
        rows: "key = 'hours' AND value = 'off'",
        mirror: None,
        mirrored: None,
        clash: "REPLACE",
        of_a_person: false,
    },
    // A lost record nobody has answered for keeps everyone from being recorded.
    Fence {
        table: "meta",
        columns: "key, value",
        rows: "key = 'notice.fence_loss'",
        mirror: Some("fence_meta"),
        mirrored: None,
        clash: "IGNORE",
        of_a_person: false,
    },
];

/// Writes the fences of `truth` into `cache` and, when `take_out`, removes what they keep out, in
/// one transaction; says how many exchanges went. The mark of a whole copy is left to the caller.
pub(crate) fn mirror(
    cache: &mut Connection,
    truth: &Connection,
    take_out: bool,
) -> anyhow::Result<usize> {
    let tx = write(cache)?;
    let copied = || FENCES.iter().filter_map(|f| Some((f.mirror?, f)));
    for (table, _) in copied().rev() {
        // The mark is the caller's to keep or set.
        let kept = match table {
            "fence_meta" => "key IS NOT ?1",
            _ => "?1 IS NOT NULL",
        };
        tx.execute(&format!("DELETE FROM {table} WHERE {kept}"), [MARK])?;
    }
    for (table, fence) in copied() {
        let rows = fence.mirrored.unwrap_or(fence.rows);
        let mut from = truth.prepare(&format!(
            "SELECT {} FROM {} WHERE {}",
            fence.columns,
            fence.table,
            rows.replace("{facts}", FACTS)
        ))?;
        let columns = from.column_count();
        let slots = vec!["?"; columns].join(", ");
        let mut to = tx.prepare(&format!(
            "INSERT INTO {table}({}) VALUES ({slots})",
            fence.columns
        ))?;
        let mut rows = from.query([])?;
        while let Some(row) = rows.next()? {
            let values = (0..columns)
                .map(|i| row.get::<_, Value>(i))
                .collect::<Result<Vec<_>, _>>()?;
            to.execute(params_from_iter(values))?;
        }
    }
    let mut removed = 0;
    if take_out {
        removed = self::take_out(&tx, truth, "session_")?;
    }
    tx.commit()?;
    Ok(removed)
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
    under_with(brain_note::floor::floors_enabled(), cwd, folder)
}

/// `under` with the gate given: while floors are on, by the one path normaliser; without, by
/// path components as it always was.
pub fn under_with(floors: bool, cwd: &str, folder: &Path) -> bool {
    !cwd.is_empty()
        && if floors {
            brain_note::under_with(true, Path::new(cwd), folder)
        } else {
            Path::new(cwd).starts_with(folder)
        }
}

/// The name Claude Code gives the project folder of a working folder, as far as it can be known:
/// of a longer one, what Claude Code keeps before the suffix of its own.
pub fn project_name(folder: &Path) -> String {
    // A trailing separator is dropped, the root's own kept.
    let mut name = mapped(&folder.components().as_path().to_string_lossy());
    name.truncate(NAME_KEPT);
    name
}

/// Whether a project folder is `folder`'s or one below it. The name cannot tell a separator from a
/// dash, so a dashed sibling counts too.
pub fn project_under(project: &str, folder: &Path) -> bool {
    // The root is trimmed to nothing, so every project is below it.
    let folder = folder.to_string_lossy();
    let mut stem = mapped(folder.trim_end_matches(std::path::is_separator));
    // Claude Code keeps this much of a longer name and adds a suffix of its own.
    stem.truncate(NAME_KEPT);
    !folder.is_empty()
        && project
            .strip_prefix(&stem)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
}

const NAME_KEPT: usize = 200;

fn mapped(path: &str) -> String {
    // One dash per UTF-16 unit, as Claude Code's own replacement counts them.
    path.chars()
        .flat_map(|c| match c.is_ascii_alphanumeric() {
            true => std::iter::repeat_n(c, 1),
            false => std::iter::repeat_n('-', c.len_utf16()),
        })
        .collect()
}

fn state(conn: &Connection, sql: &str, file: &Path) -> anyhow::Result<Option<(u64, i64)>> {
    Ok(conn
        .query_row(sql, [key(file)], |r| {
            Ok((r.get::<_, i64>(0)? as u64, r.get(1)?))
        })
        .optional()?)
}

fn meta(conn: &Connection, key: &str) -> anyhow::Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT value FROM session_meta WHERE key = ?1",
            [key],
            |r| r.get(0),
        )
        .optional()?)
}

fn set_meta(conn: &Connection, key: &str, value: &str) -> anyhow::Result<()> {
    conn.execute(
        "INSERT INTO session_meta(key, value) VALUES (?1, ?2)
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
    let mut st = conn.prepare("SELECT folder FROM session_skips ORDER BY folder")?;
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
    /// Agents were unticked. Never ticked and a record that was lost say nothing.
    unticked: bool,
}

impl Refusals {
    /// The fences `truth` holds, with nothing said before `oldest` kept either.
    fn load(truth: &Connection, oldest: Timestamp) -> anyhow::Result<Refusals> {
        let mut st = truth
            .prepare("SELECT value, last, folder FROM session_tombstones WHERE kind = 'days'")?;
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
            oldest,
            skips: skips(truth)?,
            days: ranges,
            unticked: meta(truth, "agents")?.as_deref() == Some("0"),
        })
    }

    /// Removes what these keep out from the word tables of `conn` whose names start `prefix`.
    fn take_out(
        &self,
        conn: &Connection,
        truth: &Connection,
        prefix: &str,
    ) -> rusqlite::Result<usize> {
        let ids = self.kept_out(conn, truth, prefix)?;
        remove(conn, prefix, &ids)
    }

    /// Whether nothing is fenced.
    fn none(&self, truth: &Connection) -> anyhow::Result<bool> {
        let tombstoned: bool = truth.query_row(
            "SELECT EXISTS (SELECT 1 FROM session_tombstones)",
            [],
            |r| r.get(0),
        )?;
        Ok(!tombstoned && self.skips.is_empty() && !self.unticked)
    }

    fn refuse(&self, truth: &Connection, exchange: &Exchange) -> anyhow::Result<bool> {
        let records = exchange.records.iter().chain([&exchange.uuid]);
        Ok(exchange.at < self.oldest
            || (self.unticked && exchange.agent)
            || self.fenced(
                truth,
                exchange.cwd.as_deref().unwrap_or_default(),
                (exchange.at, exchange.until),
                std::slice::from_ref(&exchange.session),
                &records.cloned().collect::<Vec<_>>(),
            )?)
    }

    /// Whether a fence keeps out what was said in `cwd` over `said`, under any of `sessions` or
    /// holding any of `records`.
    fn fenced(
        &self,
        truth: &Connection,
        cwd: &str,
        said: (Timestamp, Timestamp),
        sessions: &[String],
        records: &[String],
    ) -> rusqlite::Result<bool> {
        let (first, last) = (day_of(said.0), day_of(said.1));
        let dated = self.days.iter().any(|(from, to, folder)| {
            first <= *to && last >= *from && (folder.is_empty() || under(cwd, Path::new(folder)))
        });
        if dated || self.skips.iter().any(|s| under(cwd, s)) {
            return Ok(true);
        }
        let mut dead = truth
            .prepare_cached("SELECT 1 FROM session_tombstones WHERE kind = ?1 AND value = ?2")?;
        for session in sessions {
            if dead.exists(["session", session])? {
                return Ok(true);
            }
        }
        for record in records {
            if dead.exists(["record", record])? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The ids of the exchanges of `conn`, whose tables start `prefix`, that a fence keeps out.
    fn kept_out(
        &self,
        conn: &Connection,
        truth: &Connection,
        prefix: &str,
    ) -> rusqlite::Result<Vec<i64>> {
        let mut out = Vec::new();
        if !truth.query_row(
            "SELECT EXISTS (SELECT 1 FROM session_tombstones)",
            [],
            |r| r.get(0),
        )? && self.skips.is_empty()
            && !self.unticked
        {
            return Ok(out);
        }
        let mut st = conn.prepare(&format!(
            "SELECT id, ifnull(cwd, ''), at, until, session, agent FROM {prefix}exchanges"
        ))?;
        let mut held = conn.prepare(&format!(
            "SELECT record FROM {prefix}records WHERE exchange = ?1"
        ))?;
        let mut seen = conn.prepare(&format!(
            "SELECT session FROM {prefix}seen WHERE exchange = ?1"
        ))?;
        let mut rows = st.query([])?;
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            let time = |i| {
                Timestamp::from_millisecond(row.get(i)?)
                    .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))
            };
            let mut sessions = seen
                .query_map([id], |r| r.get(0))?
                .collect::<Result<Vec<String>, _>>()?;
            sessions.push(row.get(4)?);
            let records = held
                .query_map([id], |r| r.get(0))?
                .collect::<Result<Vec<String>, _>>()?;
            let cwd: String = row.get(1)?;
            if (self.unticked && row.get(5)?)
                || self.fenced(truth, &cwd, (time(2)?, time(3)?), &sessions, &records)?
            {
                out.push(id);
            }
        }
        Ok(out)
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
            "SELECT id FROM session_exchanges WHERE uuid = ?1",
            [&exchange.uuid],
            |r| r.get(0),
        )
        .optional()?;
    let replaces = match stored {
        Some(id) => {
            let mut st = conn.prepare_cached(
                "SELECT record FROM session_records WHERE exchange = ?1 AND held",
            )?;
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
                "INSERT INTO session_exchanges(uuid, session, at, until, agent, text)
                 VALUES (?1, '', 0, 0, 0, '')",
                [&exchange.uuid],
            )?;
            conn.last_insert_rowid()
        }
    };
    if replaces {
        conn.execute(
            "UPDATE session_exchanges SET session = ?2, cwd = ?3, branch = ?4, at = ?5, agent = ?6,
                 text = ?7, until = ?8, title = ?9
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
        "UPDATE session_exchanges SET typed = max(typed, ?2) WHERE id = ?1",
        params![id, exchange.typed],
    )?;
    for record in records {
        conn.execute(
            "INSERT INTO session_records(exchange, record, held) VALUES (?1, ?2, ?3)
             ON CONFLICT(exchange, record) DO UPDATE SET held = max(held, excluded.held)",
            params![id, record, replaces],
        )?;
    }
    conn.execute(
        "INSERT OR IGNORE INTO session_seen(exchange, session) VALUES (?1, ?2)",
        params![id, exchange.session],
    )?;
    Ok(())
}

fn refuse_records(conn: &Connection, records: &BTreeSet<String>, made: i64) -> anyhow::Result<()> {
    let mut st = conn.prepare(
        "INSERT OR IGNORE INTO session_tombstones(kind, value, made)
             VALUES ('record', ?1, ?2)",
    )?;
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
    let mut st = conn.prepare("SELECT exchange, record FROM session_records")?;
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
                EXISTS (SELECT 1 FROM session_seen s
                        WHERE s.exchange = e.id AND s.session = ?1)
         FROM session_exchanges e",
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
            let mut under =
                conn.prepare_cached("SELECT session FROM session_seen WHERE exchange = ?1")?;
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

/// Every removal: the exchanges of the tables starting `prefix`, and the names of the sessions
/// they were said in, which may have been made from what goes. A later read names them again
/// unless it refuses something.
fn remove(conn: &Connection, prefix: &str, ids: &[i64]) -> rusqlite::Result<usize> {
    let mut named = conn.prepare(&format!(
        "DELETE FROM {prefix}titles WHERE session IN (
             SELECT s.session FROM {prefix}seen s JOIN {prefix}exchanges e ON e.id = s.exchange
             WHERE e.id = ?1 AND e.agent = 0)"
    ))?;
    let mut st = conn.prepare(&format!("DELETE FROM {prefix}exchanges WHERE id = ?1"))?;
    for id in ids {
        named.execute([id])?;
        st.execute([id])?;
    }
    Ok(ids.len())
}

#[cfg(test)]
mod search_plan_tests {
    use super::*;

    fn explain(conn: &Connection, sql: &str, args: impl rusqlite::Params) -> String {
        let mut st = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        st.query_map(args, |r| r.get::<_, String>(3))
            .unwrap()
            .map(Result::unwrap)
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn search_defers_title_fallback_past_the_cut_and_scopes_holding_to_judged_ids() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::open(
            &dir.path().join(files::CACHE),
            CACHE_SESSIONS_MIGRATIONS,
            db::Durability::Normal,
        )
        .unwrap();
        let search_plan = explain(
            &conn,
            SEARCH_SQL,
            params!["\"glaze\"", JUDGED as i64, None::<&str>],
        );
        let cut = search_plan
            .find("MATERIALIZE top")
            .or_else(|| search_plan.find("CO-ROUTINE top"))
            .unwrap_or_else(|| panic!("expected top CTE before fallback title:\n{search_plan}"));
        let scan_top = search_plan
            .find("SCAN top")
            .unwrap_or_else(|| panic!("expected outer SCAN top:\n{search_plan}"));
        let fallback = search_plan
            .find("CORRELATED SCALAR SUBQUERY")
            .unwrap_or_else(|| panic!("expected title fallback subquery:\n{search_plan}"));
        assert!(cut < scan_top && scan_top < fallback, "{search_plan}");

        let holding_plan = explain(&conn, HOLDING_SQL, params!["\"glaze\"", "[1,2]"]);
        assert!(holding_plan.contains("json_each"), "{holding_plan}");
        assert!(holding_plan.contains("0:=M1"), "{holding_plan}");
    }

    #[test]
    fn cte_keeps_fallback_title_and_holding_returns_only_named_rowids() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::open(
            &dir.path().join(files::CACHE),
            CACHE_SESSIONS_MIGRATIONS,
            db::Durability::Normal,
        )
        .unwrap();
        for (uuid, sess, at, text, title) in [
            ("u1", "s1", 1000, "kiln shelf note", Some("first question")),
            ("u2", "s1", 2000, "glaze recipe for kiln", Some("later")),
            ("u3", "s2", 3000, "glaze glaze note", Some("from exchange")),
            ("u4", "s3", 4000, "glaze asking session", Some("excluded")),
        ] {
            conn.execute(
                "INSERT INTO session_exchanges(uuid, session, at, until, agent, text, title)
                 VALUES (?1, ?2, ?3, ?3, 0, ?4, ?5)",
                params![uuid, sess, at, text, title],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO session_titles(session, title, rank) VALUES ('s2', 'named title', 2)",
            [],
        )
        .unwrap();
        let mut st = conn.prepare(SEARCH_SQL).unwrap();
        let rows: Vec<(String, Option<String>, i64)> = st
            .query_map(params!["\"glaze\"", JUDGED as i64, Some("s3")], |r| {
                Ok((r.get(0)?, r.get(2)?, r.get(6)?))
            })
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(rows.len(), 2, "{rows:?}");
        // Explicit session_titles wins for s2; unnamed s1 takes its earliest exchange title.
        let by_sess: std::collections::HashMap<_, _> = rows
            .iter()
            .map(|(s, t, id)| (s.as_str(), (t.as_deref(), *id)))
            .collect();
        assert_eq!(by_sess["s2"].0, Some("named title"));
        assert_eq!(by_sess["s1"].0, Some("first question"));
        let only_s1 = serde_json::to_string(&[by_sess["s1"].1]).unwrap();
        let held: Vec<i64> = conn
            .prepare(HOLDING_SQL)
            .unwrap()
            .query_map(params!["\"glaze\"", only_s1], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(held, [by_sess["s1"].1]);
    }
}

#[cfg(test)]
mod folder_search_tests {
    use super::*;

    /// A search builds one table to hold the question, whatever number of folders it weighs.
    #[test]
    fn a_search_holds_the_question_once_however_many_folders_it_weighs() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::open(
            &dir.path().join(files::CACHE),
            CACHE_SESSIONS_MIGRATIONS,
            db::Durability::Normal,
        )
        .unwrap();
        for i in 0..50 {
            conn.execute(
                "INSERT INTO session_exchanges(uuid, session, cwd, at, until, agent, text)
                 VALUES (?1, ?1, ?2, 1, 1, 0, 'x')",
                params![format!("s{i}"), format!("/work/folder-{i}")],
            )
            .unwrap();
        }
        let sessions = Sessions {
            truth: crate::db::open_memory().unwrap(),
            conn,
            data: dir.path().to_path_buf(),
            now: Timestamp::UNIX_EPOCH,
        };
        let before = crate::search::BUILT.with(|n| n.get());
        sessions.worked_in("who works on folder 7", None).unwrap();
        assert_eq!(crate::search::BUILT.with(|n| n.get()) - before, 1);
    }
}
