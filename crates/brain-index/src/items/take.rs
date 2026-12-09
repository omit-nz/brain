//! A source's run taken into the store in one transaction: each record a revision of its item,
//! taken, unchanged or refused, and each measure a point of its series.

use std::fmt;

use anyhow::bail;
use jiff::Timestamp;
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, named_params, params};
use sha2::{Digest, Sha256};

use super::record::identifier;
use super::{Line, Record, Rev, Run};
use crate::people::{HeldNames, Scope, Verdict, held_names, may_record, names_in};
use crate::store::Store;

/// A run that prints more records than this floods, and is taken and said.
pub const FLOOD: usize = 10_000;

/// The points of one series: a feed's measure of one name, dims and window length.
const SERIES: &str = "feed = :feed AND name = :name AND dims = :dims AND window = :window";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Taken(Counts),
    /// The source is newer than this brain, said by what of it this brain does not know.
    HeldNewer(String),
    Failed(End),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub taken: usize,
    pub unchanged: usize,
    /// Bad lines and records a held revision refuses.
    pub refused: usize,
    /// Points of taken records refused for overlapping a held point of their series.
    pub points_refused: usize,
    pub flood: bool,
}

/// How a run that is not taken ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    Exit(i32),
    Signal,
    TimedOut,
    NoCursor,
    TooMuchOutput,
    Unreadable,
    /// The program could not be started.
    NotStarted,
    /// The store refused what it printed, so none of it was kept.
    NotKept,
}

impl fmt::Display for End {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            End::Exit(code) => write!(f, "exit code {code}"),
            End::Signal => f.write_str("killed by a signal"),
            End::TimedOut => f.write_str("timed out"),
            End::NoCursor => f.write_str("no cursor line"),
            End::TooMuchOutput => f.write_str("too much output"),
            End::Unreadable => f.write_str("output that is not text"),
            End::NotStarted => f.write_str("could not start"),
            End::NotKept => f.write_str("brain could not keep its run"),
        }
    }
}

/// What a run printed that this brain does not know, which holds the whole run for a brain
/// update: its first newer line's.
pub fn held(lines: &[Line]) -> Option<&str> {
    lines.iter().find_map(|line| match line {
        Line::Newer { what, .. } => Some(what.as_str()),
        _ => None,
    })
}

/// Takes the run of `feed` that started from the cursor `started_from`: `None`, and nothing
/// written, when the feed is gone or its cursor has moved since. `version` is this brain's, kept
/// when the run is held as newer than it.
pub fn take(
    store: &Store,
    feed: i64,
    started_from: Option<&str>,
    ran: Result<Run, End>,
    version: &str,
    now: Timestamp,
) -> anyhow::Result<Option<Outcome>> {
    let tx = Transaction::new_unchecked(&store.conn, TransactionBehavior::Immediate)?;
    let feed_row: Option<(Option<String>, bool)> = tx
        .query_row(
            "SELECT cursor, personal FROM feeds WHERE id = ?1",
            [feed],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((_, personal)) = feed_row.filter(|(cursor, _)| cursor.as_deref() == started_from)
    else {
        return Ok(None);
    };
    let ran = ran.and_then(|run| run.cursor.map(|c| (run.lines, c)).ok_or(End::NoCursor));
    let outcome = match ran {
        Err(end) => {
            tx.execute(
                "UPDATE feeds SET failed_runs = failed_runs + 1, last_end = ?2 WHERE id = ?1",
                params![feed, end.to_string()],
            )?;
            Outcome::Failed(end)
        }
        Ok((lines, cursor)) => match held(&lines) {
            Some(what) => {
                tx.execute(
                    "UPDATE feeds SET held_newer = ?2 WHERE id = ?1",
                    params![feed, version],
                )?;
                Outcome::HeldNewer(what.to_owned())
            }
            None => {
                let key = store.item_key()?;
                let names = held_names(store)?;
                let mut counts = Counts {
                    taken: 0,
                    unchanged: 0,
                    refused: 0,
                    points_refused: 0,
                    flood: lines.len() > FLOOD,
                };
                for line in &lines {
                    let count = match line {
                        Line::Record(r) => {
                            match revise(store, feed, personal, &key, &names, r, now)? {
                                Revised::Taken { points_refused } => {
                                    counts.points_refused += points_refused;
                                    &mut counts.taken
                                }
                                Revised::Unchanged => &mut counts.unchanged,
                                Revised::Refused => &mut counts.refused,
                            }
                        }
                        _ => &mut counts.refused,
                    };
                    *count += 1;
                }
                tx.execute(
                    "UPDATE feeds SET cursor = ?2, failed_runs = 0, held_newer = NULL,
                     flooded = ?3, last_run = ?4 WHERE id = ?1",
                    params![feed, cursor, counts.flood, now.to_string()],
                )?;
                Outcome::Taken(counts)
            }
        },
    };
    tx.commit()?;
    Ok(Some(outcome))
}

enum Revised {
    Taken { points_refused: usize },
    Unchanged,
    Refused,
}

/// Writes `r` over the item it revises when it is new or newer than the held one. A personal
/// source's id is kept hashed with the store's key and its words not at all; a gone record keeps
/// the held `at` and loses its words.
fn revise(
    store: &Store,
    feed: i64,
    personal: bool,
    key: &[u8; 32],
    names: &HeldNames,
    r: &Record,
    now: Timestamp,
) -> anyhow::Result<Revised> {
    let conn = &store.conn;
    let source_id = if personal {
        personal_id(key, &r.id)
    } else {
        r.id.clone()
    };
    let held: Option<(String, Vec<u8>)> = conn
        .query_row(
            "SELECT rev, content FROM items WHERE feed = ?1 AND source_id = ?2",
            params![feed, source_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    // The content hash covers `rev`, so the same content is the same revision.
    if let Some((rev, content)) = held {
        if content == r.content {
            return Ok(Revised::Unchanged);
        }
        if r.rev.newer_than(&held_rev(&rev)?) != Some(true) {
            return Ok(Revised::Refused);
        }
    }

    // What names the item cannot be dropped and the item kept, so it is refused; its words can.
    if declined(store, names, r.labels())? {
        return Ok(Revised::Refused);
    }
    let speaks = !personal && !r.gone;
    // Words that are kept cannot hold what the labels cannot; words that are dropped cost nothing.
    if speaks && r.words().any(identifier) {
        return Ok(Revised::Refused);
    }
    let words = speaks && !declined(store, names, r.words())?;
    let rev = match r.rev {
        Rev::Time(t) => t.to_string(),
        Rev::Number(n) => n.to_string(),
    };
    let item: i64 = conn.query_row(
        "INSERT INTO items(feed, source_id, rev, content, at, title, gist, link, no_ai, gone,
                           first_read, last_revised)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11)
         ON CONFLICT(feed, source_id) DO UPDATE SET
           rev = excluded.rev, content = excluded.content,
           at = CASE WHEN excluded.gone THEN items.at ELSE excluded.at END,
           title = excluded.title, gist = excluded.gist, link = excluded.link,
           no_ai = excluded.no_ai, gone = excluded.gone, last_revised = excluded.last_revised
         RETURNING id",
        params![
            feed,
            source_id,
            rev,
            r.content.as_slice(),
            r.at.map(|at| at.to_string()),
            r.title.as_ref().filter(|_| words),
            r.gist.as_ref().filter(|_| words),
            r.link.as_ref().filter(|_| speaks),
            r.no_ai,
            r.gone,
            now.to_string()
        ],
        |row| row.get(0),
    )?;
    conn.execute("DELETE FROM item_keys WHERE item = ?1", [item])?;
    for k in &r.about {
        conn.execute(
            "INSERT INTO item_keys(item, kind, value) VALUES (?1, ?2, ?3)",
            params![item, k.kind(), k.value()],
        )?;
    }

    let mut points_refused = 0;
    for m in &r.measures {
        let dims = serde_json::to_string(&m.dims)?;
        let (start, end) = (m.start.to_string(), m.end.to_string());
        let series = named_params! {
            ":feed": feed, ":name": m.name, ":dims": dims, ":window": m.window
        };
        let point: Option<(i64, String)> = conn
            .query_row(
                &format!("SELECT id, rev FROM item_measures WHERE {SERIES} AND window_end = :end"),
                [series, named_params! {":end": end}].concat().as_slice(),
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        match point {
            Some((point, held)) => {
                if r.rev.newer_than(&held_rev(&held)?) == Some(true) {
                    conn.execute(
                        "UPDATE item_measures SET value = ?2, rev = ?3, item = ?4, unit = ?5
                         WHERE id = ?1",
                        params![point, m.value, rev, item, m.unit],
                    )?;
                }
            }
            // A point overlapping one of its series is refused, its record still taken.
            None => {
                let taken = conn.execute(
                    &format!(
                        "INSERT INTO item_measures(feed, name, dims, window, item, window_start,
                                                   window_end, value, unit, rev)
                         SELECT :feed, :name, :dims, :window, :item, :start, :end, :value, :unit,
                                :rev
                         WHERE NOT EXISTS (SELECT 1 FROM item_measures WHERE {SERIES}
                           AND unixepoch(window_start, 'subsec') < unixepoch(:end, 'subsec')
                           AND unixepoch(window_end, 'subsec') > unixepoch(:start, 'subsec'))"
                    ),
                    [
                        series,
                        named_params! {
                            ":item": item, ":start": start, ":end": end, ":value": m.value,
                            ":unit": m.unit, ":rev": rev
                        },
                    ]
                    .concat()
                    .as_slice(),
                )?;
                if taken == 0 {
                    points_refused += 1;
                }
            }
        }
    }
    Ok(Revised::Taken { points_refused })
}

/// Whether anyone `texts` name said no to being recorded.
fn declined<'a>(
    store: &Store,
    names: &HeldNames,
    texts: impl Iterator<Item = &'a str>,
) -> anyhow::Result<bool> {
    let named: Vec<_> = texts.flat_map(|text| names_in(names, text)).collect();
    match may_record(store, &named, Scope::Record) {
        Verdict::Allow => Ok(false),
        Verdict::Declined => Ok(true),
        // Kept without its words, the item would read as unchanged on every later run.
        Verdict::Unreadable => bail!("who said no to being recorded could not be read"),
    }
}

/// The id a personal source's item is kept by: its own, hashed with the store's key.
pub(crate) fn personal_id(key: &[u8; 32], id: &str) -> String {
    Sha256::new()
        .chain_update(key)
        .chain_update(id)
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A `rev` as the store holds it: a whole number, or a time.
fn held_rev(rev: &str) -> anyhow::Result<Rev> {
    Ok(match rev.parse() {
        Ok(n) => Rev::Number(n),
        Err(_) => Rev::Time(rev.parse()?),
    })
}
