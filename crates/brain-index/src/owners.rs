//! Owners: rooms whose posts start a named reader's run in a folder the person said yes to, and
//! the record of those runs, with the limits every start is held to.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::bail;
use brain_platform::fs::wait_at_gate;
use jiff::{SignedDuration, Timestamp};
use rusqlite::types::Type;
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};

use crate::activity::Activity;
use crate::store::Store;

/// How long a run may take before its group is stopped.
pub const RUN_LIMIT: Duration = Duration::from_secs(600);
/// How long a stopped run is given to end before it is killed.
pub const GRACE: Duration = Duration::from_secs(10);
/// Starts a room may make in a window this long.
pub const BURST: (u32, Duration) = (3, Duration::from_secs(600));
/// Runs a room may start in a day.
pub const DAY_ROOM: u32 = 10;
/// Runs this computer may start in a day, all rooms together.
pub const DAY_MACHINE: u32 = 30;
/// Runs at once on this computer.
pub const SLOTS: usize = 2;

/// A room's owner: who reads it, where its runs work, and how they start.
#[derive(Debug, Clone, PartialEq)]
pub struct Owner {
    pub room: String,
    /// The name the owner reads the room as.
    pub reader: String,
    /// `reader` as a post's addressee is matched, worked out by the caller.
    pub name_key: String,
    pub folder: PathBuf,
    /// The canonical common git folder the person said yes to.
    pub repo: PathBuf,
    pub start: Vec<String>,
    pub env: BTreeMap<String, String>,
    /// Kept to the whole second, as a post's `posted` is.
    pub declared: Timestamp,
}

/// How a run went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    Running,
    Done,
    Failed,
    TimedOut,
    Blocked,
    Unseen,
    /// The room's first start refused for the day's limits.
    OverDay,
}

impl How {
    const ALL: [How; 7] = [
        How::Running,
        How::Done,
        How::Failed,
        How::TimedOut,
        How::Blocked,
        How::Unseen,
        How::OverDay,
    ];

    fn as_str(self) -> &'static str {
        match self {
            How::Running => "running",
            How::Done => "done",
            How::Failed => "failed",
            How::TimedOut => "timed_out",
            How::Blocked => "blocked",
            How::Unseen => "unseen",
            How::OverDay => "over_day",
        }
    }

    fn parse(text: &str) -> Option<How> {
        How::ALL.into_iter().find(|how| how.as_str() == text)
    }
}

/// What `begin_run` let happen.
#[derive(Debug)]
pub enum Begun {
    /// A run may start: its row.
    Run { id: i64 },
    /// The room started too many runs in the last `BURST.1`; nothing is written.
    Burst,
    /// The day's limit is reached; `first` when this is the room's first refusal of the day.
    OverDay { first: bool },
}

/// A run as the record holds it.
#[derive(Debug, Clone)]
pub struct Run {
    pub room: String,
    pub started: Timestamp,
    pub ended: Option<Timestamp>,
    pub exit: Option<i32>,
    pub how: How,
    /// The posts the run was started for.
    pub listed: Vec<String>,
    /// The copy left behind when the run's commits could not be brought back.
    pub kept: Option<String>,
    /// The size of that copy as the run kept it.
    pub kept_bytes: u64,
}

/// `at` to the whole second, as the record writes every time, so text order is time order.
fn seconds(at: Timestamp) -> String {
    Timestamp::from_second(at.as_second())
        .expect("a second of a valid time is valid")
        .to_string()
}

/// Column `i` held text that does not read as what it should.
fn unread(i: usize, e: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(i, Type::Text, e.into())
}

fn time(r: &rusqlite::Row, i: usize) -> rusqlite::Result<Timestamp> {
    r.get::<_, String>(i)?.parse().map_err(|e| unread(i, e))
}

impl Store {
    /// Every room's owner, by room.
    pub fn owners(&self) -> anyhow::Result<Vec<Owner>> {
        let mut st = self.conn.prepare(
            "SELECT room, reader, name_key, folder, repo, start, env, declared FROM owners
             ORDER BY room",
        )?;
        let rows = st.query_map([], |r| {
            Ok(Owner {
                room: r.get(0)?,
                reader: r.get(1)?,
                name_key: r.get(2)?,
                folder: PathBuf::from(r.get::<_, String>(3)?),
                repo: PathBuf::from(r.get::<_, String>(4)?),
                start: serde_json::from_str(&r.get::<_, String>(5)?).map_err(|e| unread(5, e))?,
                env: serde_json::from_str(&r.get::<_, String>(6)?).map_err(|e| unread(6, e))?,
                declared: time(r, 7)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Makes `owner` its room's owner in place of any before it. A name another room's owner
    /// reads as is refused, naming that room.
    pub fn set_owner(&self, owner: &Owner) -> anyhow::Result<()> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let holder: Option<(String, String)> = tx
            .query_row(
                "SELECT reader, room FROM owners WHERE name_key = ?1 AND room != ?2",
                params![owner.name_key, owner.room],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((reader, room)) = holder {
            bail!("{reader} already owns room {room}; one name owns one room");
        }
        tx.execute(
            "INSERT OR REPLACE INTO owners(room, reader, name_key, folder, repo, start, env,
                                           declared)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                owner.room,
                owner.reader,
                owner.name_key,
                owner.folder.to_string_lossy(),
                owner.repo.to_string_lossy(),
                serde_json::to_string(&owner.start)?,
                serde_json::to_string(&owner.env)?,
                seconds(owner.declared),
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Takes `room`'s owner away; `false` when it had none.
    pub fn remove_owner(&self, room: &str) -> anyhow::Result<bool> {
        Ok(self
            .conn
            .execute("DELETE FROM owners WHERE room = ?1", [room])?
            > 0)
    }
}

/// The runs `room` started after `since`; a refusal for the day is no start.
fn started_after(tx: &rusqlite::Connection, room: &str, since: Timestamp) -> anyhow::Result<u32> {
    Ok(tx.query_row(
        "SELECT count(*) FROM runs WHERE room = ?1 AND how != 'over_day' AND started > ?2",
        params![room, seconds(since)],
        |r| r.get(0),
    )?)
}

impl Activity {
    /// Decides in one write lock whether `room` may start a run at `now` for the posts `listed`,
    /// and records it when it may. The caller holds the room's run lock, so a `running` row of
    /// the room is a run killed with brain: it is ended `failed`, and its process group, as
    /// `(pgid, leader_start)`, is handed back beside whatever was decided, since its command may
    /// still run.
    pub fn begin_run(
        &self,
        room: &str,
        listed: &[String],
        now: Timestamp,
        day_start: Timestamp,
    ) -> anyhow::Result<(Begun, Vec<(i32, String)>)> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let stale = {
            let mut st = tx.prepare(
                "SELECT pgid, leader_start FROM runs
                 WHERE room = ?1 AND how = 'running' AND pgid IS NOT NULL
                       AND leader_start IS NOT NULL",
            )?;
            st.query_map([room], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<Vec<_>, _>>()?
        };
        tx.execute(
            "UPDATE runs SET how = 'failed', ended = ?2 WHERE room = ?1 AND how = 'running'",
            params![room, seconds(now)],
        )?;
        let day = seconds(day_start);
        let listed = listed.join("\n");
        let (room_day, machine_day): (u32, u32) = tx.query_row(
            "SELECT count(*) FILTER (WHERE room = ?1), count(*) FROM runs
             WHERE how != 'over_day' AND started >= ?2",
            params![room, day],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let window = SignedDuration::try_from(BURST.1)?;
        let burst = started_after(&tx, room, now - window)?;
        wait_at_gate("BRAIN_TEST_BEGIN_GATE");
        let begun = if room_day >= DAY_ROOM || machine_day >= DAY_MACHINE {
            let wrote = tx.execute(
                "INSERT INTO runs(room, started, how, listed)
                 SELECT ?1, ?2, 'over_day', ?3
                 WHERE NOT EXISTS (SELECT 1 FROM runs WHERE room = ?1 AND how = 'over_day'
                                                          AND started >= ?4)",
                params![room, seconds(now), listed, day],
            )?;
            Begun::OverDay { first: wrote == 1 }
        } else if burst >= BURST.0 {
            Begun::Burst
        } else {
            tx.execute(
                "INSERT INTO runs(room, started, how, listed) VALUES (?1, ?2, 'running', ?3)",
                params![room, seconds(now), listed],
            )?;
            Begun::Run {
                id: tx.last_insert_rowid(),
            }
        };
        tx.commit()?;
        Ok((begun, stale))
    }

    /// The runs `room` started after `since`.
    pub fn started_since(&self, room: &str, since: Timestamp) -> anyhow::Result<u32> {
        started_after(&self.conn, room, since)
    }

    /// Records the process group run `id`'s command leads, and when its leader started.
    pub fn started(&self, id: i64, pgid: i32, leader_start: Option<String>) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE runs SET pgid = ?2, leader_start = ?3 WHERE id = ?1",
            params![id, pgid, leader_start],
        )?;
        Ok(())
    }

    pub fn end_run(
        &self,
        id: i64,
        how: How,
        exit: Option<i32>,
        now: Timestamp,
    ) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE runs SET how = ?2, exit = ?3, ended = ?4 WHERE id = ?1",
            params![id, how.as_str(), exit, seconds(now)],
        )?;
        Ok(())
    }

    /// Marks run `id` as one whose commits could not be brought back, left in `copy` of `bytes`.
    pub fn kept(&self, id: i64, copy: &str, bytes: u64) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE runs SET kept = ?2, kept_bytes = ?3 WHERE id = ?1",
            params![id, copy, i64::try_from(bytes).unwrap_or(i64::MAX)],
        )?;
        Ok(())
    }

    /// The last commit known clean in the copy at `copy`, as owner-run recorded it.
    pub fn checked(&self, copy: &str) -> anyhow::Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT checked FROM copies WHERE copy = ?1", [copy], |r| {
                r.get(0)
            })
            .optional()?)
    }

    /// Records `commit` as the last known clean in the copy at `copy`.
    pub fn set_checked(&self, copy: &str, commit: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT INTO copies(copy, checked) VALUES (?1, ?2)
             ON CONFLICT(copy) DO UPDATE SET checked = excluded.checked",
            params![copy, commit],
        )?;
        Ok(())
    }

    /// Each room's newest run, by room.
    pub fn last_runs(&self) -> anyhow::Result<Vec<Run>> {
        let mut st = self.conn.prepare(
            "SELECT room, started, ended, exit, how, listed, kept, coalesce(kept_bytes, 0) FROM runs r
             WHERE id = (SELECT max(id) FROM runs WHERE room = r.room)
             ORDER BY room",
        )?;
        let rows = st.query_map([], |r| {
            let how: String = r.get(4)?;
            Ok(Run {
                room: r.get(0)?,
                started: time(r, 1)?,
                ended: r
                    .get::<_, Option<String>>(2)?
                    .map(|t| t.parse().map_err(|e| unread(2, e)))
                    .transpose()?,
                exit: r.get(3)?,
                how: How::parse(&how).ok_or_else(|| unread(4, format!("no run ends {how}")))?,
                listed: r.get::<_, String>(5)?.lines().map(String::from).collect(),
                kept: r.get(6)?,
                kept_bytes: r.get::<_, i64>(7)?.try_into().unwrap_or(0),
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}
