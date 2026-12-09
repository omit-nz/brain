//! The index: one SQLite file of notes, their text and links, rebuilt from the vault and the store.
//! The store holds each note's record: who it is, what the person told brain about it, and its
//! history. Beside them, two more stores keep what the index cannot rebuild: the activity store
//! (counts and gaps) and what was said in past sessions.

pub mod activity;
pub mod db;
pub mod embed;
pub mod files;
pub mod identity;
mod links;
pub mod people;
pub mod profiles;
mod recent;
mod reindex;
mod search;
pub mod sessions;
mod sharing;
pub mod store;
mod told;
pub mod upgrade;
pub mod vaults;

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Context;
use brain_note::Kind;
use rusqlite::{Connection, OptionalExtension};

pub use embed::{Embedded, HashEmbedder, TokenCount};
pub use reindex::Reindexed;
pub use reindex::words_hash;
pub use search::{Found, Hit, Query, RERANK_FLOOR, Scope, Scores, answers, is_gap};
pub use sharing::NOTHING_SHARED;
pub use told::{Link, Made, Sorted};

/// The index holds another vault's notes than the one asked for, and only a writer rebuilds it.
/// Displayed as a person at a terminal reads it.
#[derive(Debug)]
pub struct OtherVault {
    pub held: String,
    pub asked: PathBuf,
}

impl fmt::Display for OtherVault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "brain's index still holds {}; it is being rebuilt for {} (or run `brain index`)",
            self.held,
            self.asked.display()
        )
    }
}

impl std::error::Error for OtherVault {}

pub struct Index {
    conn: Connection,
}

impl Index {
    /// The index and the store in the data folder `data`. Neither is made here: until both exist
    /// the answer is `Updating`.
    pub fn open(data: &Path) -> anyhow::Result<Index> {
        let conn = db::open_existing(
            &data.join(files::INDEX),
            db::INDEX_MIGRATIONS,
            db::Durability::Normal,
        )?
        .ok_or(store::Updating)?;
        Index::with_store(conn, data)
    }

    /// A new index beside the store, built under a temporary name that the upgrade renames into
    /// place once a pass has filled it; a leftover from a cut run is started again.
    pub fn building(data: &Path) -> anyhow::Result<Index> {
        let built = data.join(files::building(files::INDEX));
        db::clear(&built)?;
        let conn = db::open(&built, db::INDEX_MIGRATIONS, db::Durability::Normal)?;
        Index::with_store(conn, data)
    }

    fn with_store(conn: Connection, data: &Path) -> anyhow::Result<Index> {
        db::attach(&conn, &data.join(files::STORE), "store", store::MIGRATIONS)?;
        conn.execute_batch(
            "CREATE TEMP VIEW known AS
             SELECT n.*, COALESCE(s.owner, n.owner) AS told_owner, s.review AS told_review,
                    s.confirmed,
                    s.confirmed_hash, s.kept, s.status, s.status_at, s.first_seen, s.changed,
                    s.changed_file_ns, s.said AS told_said, s.birth_ns, s.words_hash AS told_words
             FROM main.notes n JOIN store.notes s ON s.id = n.note",
        )?;
        sharing::attach(&conn)?;
        Ok(Index { conn })
    }

    /// The notices `door` has not said, each with its kind.
    pub fn notices(&self, door: store::Door) -> anyhow::Result<Vec<(&'static str, String)>> {
        let mut unsaid = Vec::new();
        for kind in store::NOTICES {
            unsaid.extend(self.notice(kind, door)?.map(|text| (kind, text)));
        }
        Ok(unsaid)
    }

    /// The notice `kind`, unless `door` has said these very words (or, as an earlier release
    /// marked it, said the kind).
    pub fn notice(&self, kind: &str, door: store::Door) -> anyhow::Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT value FROM store.meta WHERE key = ?1
                 AND NOT EXISTS (SELECT 1 FROM store.meta s WHERE s.key = ?2
                                 AND (s.value = 'yes' OR s.value = store.meta.value))",
                [store::notice_key(kind), store::said_key(kind, door)],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Records that `door` has said the notice `kind` in these `text` words, so a notice raised
    /// with other words meanwhile is still said. A store another writer holds is given up on at
    /// once, since a session start has five seconds in all; the notice is then said again.
    pub fn said(&self, kind: &str, door: store::Door, text: &str) -> anyhow::Result<()> {
        self.conn.busy_timeout(Duration::from_millis(100))?;
        let wrote = self.conn.execute(
            "INSERT INTO store.meta(key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [store::said_key(kind, door), text.to_string()],
        );
        self.conn.busy_timeout(Duration::from_millis(db::BUSY_MS))?;
        wrote?;
        Ok(())
    }

    /// Refuses to answer for `vault` from another vault's notes. An index that names no vault yet
    /// answers until its first pass.
    pub fn check(&self, vault: &Path) -> anyhow::Result<()> {
        let held: Option<String> = self
            .conn
            .query_row("SELECT value FROM main.meta WHERE key = 'vault'", [], |r| {
                r.get(0)
            })
            .optional()?;
        let vault = vault.canonicalize().unwrap_or_else(|_| vault.to_path_buf());
        let this: Option<String> = self
            .conn
            .query_row(
                "SELECT id FROM store.vaults WHERE path = ?1",
                [vault.to_string_lossy()],
                |r| r.get(0),
            )
            .optional()?;
        let Some(held) = held.filter(|held| Some(held) != this.as_ref()) else {
            return Ok(());
        };
        // A folder that moved, and that no pass has rebound yet, is still the vault. Only a mark
        // can say so, and with one no notes are read to find out.
        if matches!(brain_note::mark::read(&vault), Ok(Some(_)))
            && vaults::look(&self.conn, "store", &vault)?
                == vaults::Recognised::Rebind(held.clone())
        {
            return Ok(());
        }
        let path: String = self
            .conn
            .query_row(
                "SELECT path FROM store.vaults WHERE id = ?1",
                [&held],
                |r| r.get(0),
            )
            .optional()?
            .filter(|path: &String| !path.is_empty())
            .unwrap_or_else(|| "another vault's notes".into());
        Err(OtherVault {
            held: path,
            asked: vault,
        }
        .into())
    }

    /// What is wrong with the mark in `root`, the vault this index holds.
    pub fn mark_problem(&self, root: &Path) -> anyhow::Result<Option<String>> {
        let held: Option<String> = self
            .conn
            .query_row("SELECT value FROM main.meta WHERE key = 'vault'", [], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(held.and_then(|id| vaults::mark_problem(root, &id)))
    }

    pub fn note_count(&self) -> anyhow::Result<usize> {
        let n: i64 = self
            .conn
            .query_row("SELECT count(*) FROM notes", [], |r| r.get(0))?;
        Ok(n as usize)
    }

    pub fn stats(&self) -> anyhow::Result<Stats> {
        let (notes, embedded, failed, pending): (i64, i64, i64, i64) = self.conn.query_row(
            "SELECT count(*),
                    count(*) FILTER (WHERE embedded = 1),
                    count(*) FILTER (WHERE embedded = -1),
                    count(*) FILTER (WHERE embedded = 0)
             FROM known",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        let mut skipped = BTreeMap::new();
        let mut withheld = Vec::new();
        let mut st = self
            .conn
            .prepare("SELECT path, why FROM skipped ORDER BY path")?;
        let credential = brain_note::Skip::Credential.describe();
        for row in st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            let (path, why) = row?;
            let reason = why.split(':').next().unwrap_or_default().to_string();
            *skipped.entry(reason).or_insert(0) += 1;
            if why == credential {
                withheld.push(path);
            }
        }
        let rules: Option<String> = self
            .conn
            .query_row("SELECT value FROM meta WHERE key = 'rules'", [], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(Stats {
            notes: notes as usize,
            embedded: embedded as usize,
            failed: failed as usize,
            pending: pending as usize,
            skipped,
            withheld,
            behind_rules: rules.is_some_and(|rules| rules != brain_note::RULES.to_string()),
        })
    }

    /// The vault path of the note holding `id`, if it is indexed.
    pub fn path_of(&self, id: &uuid::Uuid) -> anyhow::Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT path FROM known WHERE note = ?1",
                [id.to_string()],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// What the record was told of the indexed note at `path`: its status, its confirmation and
    /// the body that was confirmed. `None` when the index does not hold it.
    pub fn told(&self, path: &str) -> anyhow::Result<Option<Told>> {
        let row = self
            .conn
            .query_row(
                "SELECT k.status, k.status_at, k.confirmed,
                        k.confirmed IS NOT NULL AND k.confirmed_hash IS NOT k.told_words,
                        w.body
                 FROM known k LEFT JOIN store.confirmed_words w ON w.note = k.note
                 WHERE k.path = ?1",
                [path],
                |r| {
                    Ok((
                        r.get::<_, Option<String>>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, bool>(3)?,
                        r.get::<_, Option<String>>(4)?,
                    ))
                },
            )
            .optional()?;
        let Some((status, status_at, confirmed, changed_since, body)) = row else {
            return Ok(None);
        };
        Ok(Some(Told {
            status: status.as_deref().and_then(brain_note::Status::parse),
            status_at: status_at.as_deref().map(str::parse).transpose()?,
            confirmed: confirmed.as_deref().map(str::parse).transpose()?,
            changed_since,
            body,
        }))
    }

    /// What the person told brain one note is of another: a copy, a correction or a replacement.
    pub fn links_told(&self) -> anyhow::Result<Vec<(uuid::Uuid, Link, uuid::Uuid)>> {
        let mut st = self.conn.prepare(
            "SELECT from_note, kind, to_note FROM store.supersessions WHERE state = 'accepted'",
        )?;
        let rows = st.query_map([], |r| {
            Ok((record_id(r, 0)?, r.get::<_, String>(1)?, record_id(r, 2)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (from, kind, to) = row?;
            let kind = Link::parse(&kind).with_context(|| format!("no link is called {kind}"))?;
            out.push((from, kind, to));
        }
        Ok(out)
    }

    /// The note a `corrects:` line names, by the rule search reads it with.
    pub fn corrected(
        &self,
        line: &str,
        today: jiff::civil::Date,
    ) -> anyhow::Result<Option<uuid::Uuid>> {
        Ok(recent::corrected(&self.named("notes", today)?, line))
    }

    /// Whether search marks `target` overtaken by `over` on something other than a supersedes row
    /// between the two: a line in a file, a correction or a copy.
    pub fn overtakes(
        &self,
        over: &uuid::Uuid,
        target: &uuid::Uuid,
        today: jiff::civil::Date,
    ) -> anyhow::Result<bool> {
        let named = self.named("notes", today)?;
        let pair =
            |a: &uuid::Uuid, b: &uuid::Uuid| (a, b) == (over, target) || (a, b) == (target, over);
        let rows: Vec<_> = self
            .links_told()?
            .into_iter()
            .filter(|(from, kind, to)| *kind != Link::Supersedes || !pair(from, to))
            .collect();
        let marks = recent::overtakers(&named, &rows);
        let path = |id: &uuid::Uuid| {
            named
                .iter()
                .find(|n| n.record == *id)
                .map(|n| n.path.as_str())
        };
        Ok(matches!((path(over), path(target)), (Some(o), Some(t)) if marks.get(t) == Some(&o)))
    }

    /// Whether the index holds the note as the file `hash` names.
    pub fn holds(&self, id: &uuid::Uuid, hash: &[u8; 32]) -> anyhow::Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM main.notes WHERE note = ?1 AND hash = ?2)",
            rusqlite::params![id.to_string(), &hash[..]],
            |r| r.get(0),
        )?)
    }

    /// The indexed note `target` names, by id or by vault path; only notes the index holds,
    /// never another file in the vault.
    pub fn lookup(&self, target: &str) -> anyhow::Result<Option<Noted>> {
        let by = if uuid::Uuid::parse_str(target).is_ok() {
            "note"
        } else {
            "path"
        };
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT note, path, title,
                            CASE (SELECT COUNT(*) FROM known o
                                  WHERE o.frontmatter_id = k.frontmatter_id)
                              WHEN 1 THEN frontmatter_id END,
                            kind
                     FROM known k WHERE {by} = ?1"
                ),
                [target],
                |r| {
                    Ok(Noted {
                        note: record_id(r, 0)?,
                        path: r.get(1)?,
                        title: r.get(2)?,
                        frontmatter_id: r.get::<_, Option<String>>(3)?.and_then(|u| u.parse().ok()),
                        kind: Kind::parse(&r.get::<_, String>(4)?),
                    })
                },
            )
            .optional()?)
    }

    /// The gone notes that held what the person told brain, until their seven days have passed,
    /// so what was told is never lost unsaid.
    pub fn lost_told(&self, now: jiff::Timestamp) -> anyhow::Result<Vec<store::Lost>> {
        Ok(store::gone(&self.conn, "store.notes")?
            .into_iter()
            .filter(|g| g.named(now))
            .map(|g| g.lost)
            .collect())
    }

    /// The kept notes of `owner`, or of nobody, whose review falls on or before `by`, oldest
    /// review first.
    pub fn due(&self, owner: &str, by: jiff::civil::Date) -> anyhow::Result<Vec<Due>> {
        self.dues(
            "place = 'kept' AND told_review <= ?2 ORDER BY told_review, path",
            [owner, &by.to_string()],
        )
    }

    /// The confirmed notes of `owner`, or of nobody, kept or in the inbox, whose title or body
    /// changed since; a confirmation with no words held, as after a restore, counts too.
    pub fn changed_since_confirmed(&self, owner: &str) -> anyhow::Result<Vec<Due>> {
        self.dues(
            "place IN ('kept', 'inbox') AND confirmed IS NOT NULL
             AND confirmed_hash IS NOT told_words ORDER BY path",
            [owner],
        )
    }

    /// `due` of `owner` by `by`, and `changed_since_confirmed` without the first `listed` of
    /// those due, which say it on their own line.
    pub fn due_and_changed(
        &self,
        owner: &str,
        by: jiff::civil::Date,
        listed: usize,
    ) -> anyhow::Result<(Vec<Due>, Vec<Due>)> {
        let due = self.due(owner, by)?;
        let mut changed = self.changed_since_confirmed(owner)?;
        changed.retain(|c| !due.iter().take(listed).any(|d| d.note == c.note));
        Ok((due, changed))
    }

    fn dues(&self, only: &str, params: impl rusqlite::Params) -> anyhow::Result<Vec<Due>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT note, path, title, COALESCE(told_review, confirmed), kind,
                    confirmed IS NOT NULL AND confirmed_hash IS NOT told_words
             FROM known WHERE (told_owner = ?1 OR told_owner IS NULL) AND {only}"
        ))?;
        let rows = st.query_map(params, |r| {
            Ok((
                record_id(r, 0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, bool>(5)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (note, path, title, review, kind, changed_since) = row?;
            out.push(Due {
                note,
                path,
                title,
                review: review.parse()?,
                kind: Kind::parse(&kind),
                changed_since,
            });
        }
        Ok(out)
    }

    /// The notes of `owner`, or of nobody, kept or in the inbox, that the record holds open,
    /// newest set first.
    pub fn open_items(&self, owner: &str) -> anyhow::Result<Vec<Open>> {
        let mut st = self.conn.prepare(
            "SELECT note, path, title, status_at FROM known
             WHERE status = 'open' AND place IN ('kept', 'inbox')
               AND (told_owner = ?1 OR told_owner IS NULL)
             ORDER BY status_at DESC, path",
        )?;
        let rows = st.query_map([owner], |r| {
            Ok((
                record_id(r, 0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (note, path, title, status_at) = row?;
            out.push(Open {
                note,
                path,
                title,
                status_at: status_at.as_deref().map(str::parse).transpose()?,
            });
        }
        Ok(out)
    }

    /// Every kept note, newest said first and the undated last.
    pub fn newest(&self, today: jiff::civil::Date, limit: usize) -> anyhow::Result<Vec<Shown>> {
        self.shown("TRUE", [], today, limit)
    }

    /// The kept notes of `owner`, or of nobody, that have no review date and that no note
    /// corrects or supersedes, newest said first and the undated last.
    pub fn unconfirmed(
        &self,
        owner: &str,
        today: jiff::civil::Date,
        limit: usize,
    ) -> anyhow::Result<Vec<Shown>> {
        let named = self.named("notes", today)?;
        let overtaken = recent::overtakers(&named, &self.links_told()?);
        let mut out = self.shown(
            "n.told_review IS NULL AND (n.told_owner IS NULL OR n.told_owner = ?1)",
            [owner],
            today,
            usize::MAX,
        )?;
        out.retain(|note| !overtaken.contains_key(note.path.as_str()));
        out.truncate(limit);
        Ok(out)
    }

    fn shown(
        &self,
        only: &str,
        params: impl rusqlite::Params,
        today: jiff::civil::Date,
        limit: usize,
    ) -> anyhow::Result<Vec<Shown>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT n.note, n.path, n.title, n.kind, n.told_said, c.body, n.told_words
             FROM known n JOIN notes_content c ON c.id = n.id
             WHERE n.place = 'kept' AND n.path NOT LIKE 'rooms/%' AND {only}"
        ))?;
        let rows = st.query_map(params, |r| {
            Ok(Shown {
                note: record_id(r, 0)?,
                path: r.get(1)?,
                title: r.get(2)?,
                kind: Kind::parse(&r.get::<_, String>(3)?),
                said: recent::said(r.get::<_, Option<String>>(4)?.as_deref(), today),
                body: r.get(5)?,
                words_hash: r.get(6)?,
            })
        })?;
        let mut out = rows.collect::<Result<Vec<_>, _>>()?;
        // `None` sorts below every date, so the reverse puts the undated last.
        out.sort_by(|a, b| b.said.cmp(&a.said).then_with(|| a.path.cmp(&b.path)));
        out.truncate(limit);
        Ok(out)
    }

    /// The kept notes of `owner`, or of nobody, written on or after `since` that no note corrects or supersedes,
    /// newest first.
    pub fn written_since(
        &self,
        owner: &str,
        since: jiff::civil::Date,
        today: jiff::civil::Date,
    ) -> anyhow::Result<Vec<Written>> {
        let mut st = self.conn.prepare(
            "SELECT note, path, title, told_said, status FROM known
             WHERE place = 'kept' AND (told_owner = ?1 OR told_owner IS NULL)
               AND told_said IS NOT NULL",
        )?;
        let rows = st.query_map([owner], |r| {
            Ok((
                record_id(r, 0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (note, path, title, said, status) = row?;
            let Some(said) = recent::said(Some(&said), today).filter(|d| *d >= since) else {
                continue;
            };
            out.push(Written {
                note,
                path,
                title,
                said,
                status: status.as_deref().and_then(brain_note::Status::parse),
            });
        }
        let named = self.named("notes", today)?;
        let overtaken = recent::overtakers(&named, &self.links_told()?);
        out.retain(|w| !overtaken.contains_key(w.path.as_str()));
        out.sort_by(|a, b| b.said.cmp(&a.said).then_with(|| a.path.cmp(&b.path)));
        Ok(out)
    }
}

/// A kept note as it is shown to the person, room posts apart: its body is the indexed one, never
/// read again.
#[derive(Debug, Clone)]
pub struct Shown {
    pub note: uuid::Uuid,
    pub path: String,
    pub title: String,
    pub kind: Kind,
    pub said: Option<jiff::civil::Date>,
    pub body: String,
    /// The hash of its title and body as the record holds them, read with `body`. A pass
    /// records a batch's words before it indexes their bodies, so between the two this can be of
    /// newer words than `body`.
    pub words_hash: [u8; 32],
}

/// A kept note, the day it was written, and whether the record holds it open or done.
#[derive(Debug, Clone)]
pub struct Written {
    pub note: uuid::Uuid,
    pub path: String,
    pub title: String,
    pub said: jiff::civil::Date,
    pub status: Option<brain_note::Status>,
}

/// An indexed note, named.
#[derive(Debug, Clone)]
pub struct Noted {
    pub note: uuid::Uuid,
    pub path: String,
    pub title: String,
    pub kind: Kind,
    /// The id its file holds, when no other note holds it too.
    pub frontmatter_id: Option<uuid::Uuid>,
}

/// A note whose review has come, or whose words changed since they were confirmed.
#[derive(Debug, Clone)]
pub struct Due {
    pub note: uuid::Uuid,
    pub path: String,
    pub title: String,
    /// The review day, or the day it was confirmed when it has none.
    pub review: jiff::civil::Date,
    pub kind: Kind,
    /// Its title or body changed since it was confirmed.
    pub changed_since: bool,
}

/// What the record was told of a note.
#[derive(Debug, Clone)]
pub struct Told {
    pub status: Option<brain_note::Status>,
    pub status_at: Option<jiff::civil::Date>,
    pub confirmed: Option<jiff::civil::Date>,
    pub changed_since: bool,
    /// The body as it was confirmed, when brain kept it.
    pub body: Option<String>,
}

/// A note the record holds open, and the day that was set.
#[derive(Debug, Clone)]
pub struct Open {
    pub note: uuid::Uuid,
    pub path: String,
    pub title: String,
    pub status_at: Option<jiff::civil::Date>,
}

/// The record id in column `i`, which the index holds as text.
pub(crate) fn record_id(r: &rusqlite::Row, i: usize) -> rusqlite::Result<uuid::Uuid> {
    r.get::<_, String>(i)?.parse().map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(i, rusqlite::types::Type::Text, Box::new(e))
    })
}

/// What the index holds, for `brain status`.
#[derive(Debug)]
pub struct Stats {
    pub notes: usize,
    pub embedded: usize,
    pub failed: usize,
    pub pending: usize,
    /// Skipped files and failed embeddings, counted by reason.
    pub skipped: BTreeMap<String, usize>,
    /// Memory copies not searched because they look like they hold a credential.
    pub withheld: Vec<String>,
    /// Another brain's reading rules built the index, and no pass has read it since.
    pub behind_rules: bool,
}
