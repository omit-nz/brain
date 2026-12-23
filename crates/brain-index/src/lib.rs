//! The index: one SQLite file of notes, their text and links, rebuilt from the vault and the store.
//! The store holds each note's record: who it is, what the person told brain about it, and its
//! history. Beside them, two more stores keep what the index cannot rebuild: the activity store
//! (counts and gaps) and what was said in past sessions.

pub mod activity;
mod caller_view;
pub mod callers;
pub mod copies;
pub mod coreml;
pub mod db;
pub mod embed;
pub mod files;
pub mod floors;
pub mod fold;
pub mod identity;
pub mod infer;
mod links;
mod matrix;
pub mod people;
pub mod profiles;
mod recent;
mod reindex;
pub mod rerank;
mod resolve;
pub mod scrub;
mod search;
pub mod sessions;
mod sharing;
pub mod store;
pub mod upgrade;
pub mod vaults;

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use brain_note::{Kind, index_shows_no_ai, is_post, posted_at};
use rusqlite::{Connection, OptionalExtension};

pub use embed::{Embedded, HashEmbedder, TokenCount};
pub use reindex::Reindexed;
pub use resolve::{CORRECTION_LABEL, Unresolved};
pub use search::{Found, Hit, Query, RERANK_FLOOR, Scope, Scores, answers, is_gap};
pub use sharing::NOTHING_SHARED;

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
    /// What `visible_notes` hides: nothing until a door calls `as_caller`.
    hidden: caller_view::Shared,
    /// Whether floors count at all: `brain_note::floor::floors_enabled` at open. Off, every path is
    /// the open floor and nothing is recorded.
    floors: bool,
    /// The data folder, whose copies a pass scrubs of what it forgets.
    data: PathBuf,
}

/// The views every reader selects from, made again when the gate changes.
fn views(conn: &Connection, floors: bool) -> rusqlite::Result<()> {
    conn.execute_batch(
        "DROP VIEW IF EXISTS temp.shared_notes;
         DROP VIEW IF EXISTS temp.known;
         DROP VIEW IF EXISTS temp.visible_notes;",
    )?;
    conn.execute_batch(caller_view::view(floors))?;
    conn.execute_batch(
        "CREATE TEMP VIEW known AS
         SELECT n.*, COALESCE(s.owner, n.owner) AS told_owner, s.review AS told_review,
                s.confirmed,
                s.confirmed_hash, s.kept, s.status, s.status_at, s.first_seen, s.changed,
                s.changed_file_ns, s.said AS told_said, s.birth_ns
         FROM visible_notes n JOIN store.notes s ON s.id = n.note",
    )?;
    conn.execute_batch(&sharing::view(floors))
}

impl Index {
    /// The index and the store in the data folder `data`. Neither is made here: until a writer
    /// has made the store here and a pass has filled the index, the answer is `Updating`.
    pub fn open(data: &Path) -> anyhow::Result<Index> {
        if !data.join(files::BRAIN_MADE).exists() {
            return Err(store::Updating.into());
        }
        let conn = db::open_current(
            &data.join(files::CACHE),
            db::INDEX_MIGRATIONS,
            db::Durability::Normal,
            Duration::from_millis(db::BUSY_MS),
        )?;
        if !index_ready(&conn)? {
            return Err(store::Updating.into());
        }
        Index::with_store(conn, data)
    }

    /// A new index beside the store, built under a temporary name that the upgrade renames into
    /// place once a pass has filled it; a leftover from a cut run is started again.
    pub fn building(data: &Path) -> anyhow::Result<Index> {
        Index::building_with(data, &[])
    }

    /// `building`, with the namespaces `extra` that share the index's file made first.
    pub(crate) fn building_with(data: &Path, extra: &[&db::Migrations]) -> anyhow::Result<Index> {
        let built = data.join(files::building(files::CACHE));
        db::clear(&built)?;
        for migrations in extra {
            drop(db::open(&built, migrations, db::Durability::Normal)?);
        }
        let conn = db::open(&built, db::INDEX_MIGRATIONS, db::Durability::Normal)?;
        Index::with_store(conn, data)
    }

    fn with_store(conn: Connection, data: &Path) -> anyhow::Result<Index> {
        db::attach(&conn, &data.join(files::BRAIN), "store", store::MIGRATIONS)?;
        let hidden = caller_view::Shared::default();
        caller_view::attach(&conn, &hidden)?;
        sharing::attach(&conn)?;
        let floors = brain_note::floor::floors_enabled();
        views(&conn, floors)?;
        let index = Index {
            conn,
            hidden,
            floors,
            data: data.to_path_buf(),
        };
        index.load_floored()?;
        Ok(index)
    }

    /// Floors on or off whatever the build and the environment say, for tests in a debug build.
    #[cfg(debug_assertions)]
    pub fn with_floors(mut self, on: bool) -> anyhow::Result<Index> {
        self.floors = on;
        views(&self.conn, on)?;
        self.load_floored()?;
        Ok(self)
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
            .query_row("SELECT count(*) FROM visible_notes", [], |r| r.get(0))?;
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
            search_indexes_built: store::due_indexes_present(&self.conn, "store")?,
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

    /// The indexed note `target` names, by id or by vault path; only notes the index holds,
    /// never another file in the vault.
    pub fn lookup(&self, target: &str) -> anyhow::Result<Option<Noted>> {
        // An id as the index writes it, however it was typed.
        let (by, target) = match uuid::Uuid::parse_str(target) {
            Ok(id) => ("note", id.to_string()),
            Err(_) => ("path", target.to_string()),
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

    /// `owner`'s kept notes whose review falls on or before `by`, oldest review first.
    pub fn due(&self, owner: &str, by: jiff::civil::Date) -> anyhow::Result<Vec<Due>> {
        let mut st = self.conn.prepare_cached(DUE_SQL)?;
        let rows = st.query_map([owner, &by.to_string()], |r| {
            Ok((
                record_id(r, 0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (note, path, title, review, kind) = row?;
            out.push(Due {
                note,
                path,
                title,
                review: review.parse()?,
                kind: Kind::parse(&kind),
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
        let overtaken = recent::overtakers(&named);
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

    /// Every note but room posts that this caller may see, newest said first and the undated last,
    /// they too newest first by the day brain first saw them. Those of one day go by path.
    pub fn listed(&self, today: jiff::civil::Date) -> anyhow::Result<Vec<Listed>> {
        let named = self.named("notes", today)?;
        let overtaken = recent::every_overtaker(&named);
        let mut st = self
            .conn
            .prepare_cached("SELECT note, path, title, told_said, first_seen, hash FROM known")?;
        let mut rows = st.query([])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let path: String = r.get(1)?;
            if is_post_in_any_case(&path) {
                continue;
            }
            out.push(Listed {
                note: record_id(r, 0)?,
                title: r.get(2)?,
                said: recent::said(r.get::<_, Option<String>>(3)?.as_deref(), today),
                first_seen: r.get::<_, String>(4)?.parse()?,
                hash: r.get(5)?,
                overtakers: overtaken
                    .get(path.as_str())
                    .into_iter()
                    .flatten()
                    .filter(|by| !is_post_in_any_case(by))
                    .map(|by| by.to_string())
                    .collect(),
                path,
            });
        }
        out.sort_by(|a, b| {
            b.said
                .cmp(&a.said)
                .then_with(|| match a.said {
                    // The day a dated note was first seen is not shown, so it orders nothing.
                    Some(_) => std::cmp::Ordering::Equal,
                    None => b.first_seen.cmp(&a.first_seen),
                })
                .then_with(|| a.path.cmp(&b.path))
        });
        Ok(out)
    }

    /// Whether what the index holds of `note` shows that it was tagged `no-ai` when it was read.
    pub fn was_tagged(&self, note: uuid::Uuid) -> anyhow::Result<bool> {
        let held = self
            .conn
            .prepare_cached(
                "SELECT c.tags, c.body FROM known n JOIN notes_content c ON c.id = n.id
                 WHERE n.note = ?1",
            )?
            .query_row([note.to_string()], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .optional()?;
        Ok(held.is_some_and(|(tags, body)| index_shows_no_ai(&tags, &body)))
    }

    fn shown(
        &self,
        only: &str,
        params: impl rusqlite::Params,
        today: jiff::civil::Date,
        limit: usize,
    ) -> anyhow::Result<Vec<Shown>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT n.note, n.path, n.title, n.kind, n.told_said, c.body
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
            })
        })?;
        let mut out = rows.collect::<Result<Vec<_>, _>>()?;
        // `None` sorts below every date, so the reverse puts the undated last.
        out.sort_by(|a, b| b.said.cmp(&a.said).then_with(|| a.path.cmp(&b.path)));
        out.truncate(limit);
        Ok(out)
    }

    /// `owner`'s kept notes written on or after `since` that no note corrects or supersedes,
    /// newest first.
    pub fn written_since(
        &self,
        owner: &str,
        since: jiff::civil::Date,
        today: jiff::civil::Date,
    ) -> anyhow::Result<Vec<Written>> {
        if since > today {
            return Ok(Vec::new());
        }
        // The candidates start with the day a note was written when that is not in the future, so
        // a string below `since` is below it; a year below 0 does not sort as a string, so it reads
        // every dated note.
        let (mut st, bound) = if since.year() >= 0 {
            (
                self.conn.prepare_cached(WRITTEN_SINCE_SQL)?,
                Some(since.to_string()),
            )
        } else {
            (self.conn.prepare_cached(WRITTEN_SINCE_ALL_SQL)?, None)
        };
        let params: &[&dyn rusqlite::ToSql] = match &bound {
            Some(bound) => &[&owner, bound],
            None => &[&owner],
        };
        let mut rows = st.query(params)?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let Some(said) =
                recent::said(Some(r.get_ref(3)?.as_str()?), today).filter(|d| *d >= since)
            else {
                continue;
            };
            out.push(Written {
                note: record_id(r, 0)?,
                path: r.get(1)?,
                title: r.get(2)?,
                said,
            });
        }
        if out.is_empty() {
            return Ok(out);
        }
        let named = self.named("notes", today)?;
        let overtaken = recent::overtakers(&named);
        out.retain(|w| !overtaken.contains_key(w.path.as_str()));
        out.sort_by(|a, b| b.said.cmp(&a.said).then_with(|| a.path.cmp(&b.path)));
        Ok(out)
    }
}

const DUE_SQL: &str = "SELECT note, path, title, told_review, kind FROM known
     WHERE place = 'kept' AND told_owner = ?1 AND told_review <= ?2
     ORDER BY told_review, path";

const WRITTEN_SINCE_SQL: &str = "SELECT note, path, title, told_said FROM known
     WHERE place = 'kept' AND told_owner = ?1 AND told_said >= ?2";

const WRITTEN_SINCE_ALL_SQL: &str = "SELECT note, path, title, told_said FROM known
     WHERE place = 'kept' AND told_owner = ?1 AND told_said IS NOT NULL";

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
}

/// A kept note and the day it was written.
#[derive(Debug, Clone)]
pub struct Written {
    pub note: uuid::Uuid,
    pub path: String,
    pub title: String,
    pub said: jiff::civil::Date,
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

/// Whether `path` is a room post: anything under `rooms`, or `rooms/<room>/<file>` with "rooms" in
/// any ASCII case and a file name brain gives a post, `<time>-<words>`. On a disk that ignores
/// case, brain's posts land in a `Rooms` folder the person already has, under its spelling. Any
/// other name in that folder, at any depth, is the person's own note.
fn is_post_in_any_case(path: &str) -> bool {
    if is_post(Path::new(path)) {
        return true;
    }
    let mut parts = path.split('/');
    let (Some(rooms), Some(_), Some(file), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    rooms.eq_ignore_ascii_case("rooms")
        && posted_at(file).is_some()
        && file.as_bytes().get(16) == Some(&b'-')
}

/// A note as a list of notes names it.
#[derive(Debug, Clone)]
pub struct Listed {
    pub note: uuid::Uuid,
    pub path: String,
    pub title: String,
    pub said: Option<jiff::civil::Date>,
    /// The day brain first saw the note, which is not the day it was written.
    pub first_seen: jiff::civil::Date,
    /// The SHA-256 of the file's text as the index read it.
    pub hash: [u8; 32],
    /// The paths of the notes that correct or supersede this one, newest first, room posts left out.
    pub overtakers: Vec<String>,
}

impl Listed {
    /// Whether `text` is what the index read this row from, so the row's title and days are its.
    pub fn is_of(&self, text: &str) -> bool {
        self.hash == reindex::sha256(text)
    }
}

/// A kept note whose review has come.
#[derive(Debug, Clone)]
pub struct Due {
    pub note: uuid::Uuid,
    pub path: String,
    pub title: String,
    pub review: jiff::civil::Date,
    pub kind: Kind,
}

/// The record id in column `i`, which the index holds as text.
pub(crate) fn record_id(r: &rusqlite::Row, i: usize) -> rusqlite::Result<uuid::Uuid> {
    r.get::<_, String>(i)?.parse().map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(i, rusqlite::types::Type::Text, Box::new(e))
    })
}

/// Whether a pass has filled the index in `conn`'s main database: only then is it answered from.
pub(crate) fn index_ready(conn: &Connection) -> rusqlite::Result<bool> {
    if !db::has_table(conn, "meta")? {
        return Ok(false);
    }
    let ready: Option<String> = conn
        .query_row(
            "SELECT value FROM main.meta WHERE key = 'index_ready'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(ready.as_deref() == Some("1"))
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
    /// The store has the indexes `due` and `written_since` search by; a writer's start builds them.
    pub search_indexes_built: bool,
}

#[cfg(test)]
mod tests {
    use brain_note::Vault;
    use brain_platform::clock::{Clock, SystemClock};
    use brain_platform::fs::{Privacy, create_dir_private, write_atomic};

    use super::{DUE_SQL, Index, WRITTEN_SINCE_SQL, upgrade};

    fn plan(idx: &Index, sql: &str) -> String {
        let mut st = idx
            .conn
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap();
        st.query_map(rusqlite::params!["riley", "2026-12-12"], |r| {
            r.get::<_, String>(3)
        })
        .unwrap()
        .map(Result::unwrap)
        .collect::<Vec<_>>()
        .join("\n")
    }

    #[test]
    fn due_and_written_since_search_the_stores_partial_indexes() {
        let dir = tempfile::tempdir().unwrap();
        let (vault, data) = (dir.path().join("vault"), dir.path().join("data"));
        create_dir_private(&vault).unwrap();
        create_dir_private(&data).unwrap();
        let text = b"---\nowner: riley\nreview: 2026-01-01\ndate: 2026-01-01\n---\nbody\n";
        write_atomic(&vault, "a.md".as_ref(), text, Privacy::Private).unwrap();
        let v = Vault::open(&vault).unwrap();
        upgrade::ready(&data, &v, SystemClock.now()).unwrap();
        let mut idx = Index::open(&data).unwrap();
        idx.reindex(&v, SystemClock.now()).unwrap();
        let (due, written) = (plan(&idx, DUE_SQL), plan(&idx, WRITTEN_SINCE_SQL));
        assert!(due.contains("USING INDEX notes_review"), "{due}");
        assert!(written.contains("USING INDEX notes_said"), "{written}");
        for plan in [&due, &written] {
            assert!(!plan.contains("SCAN s"), "{plan}");
        }
    }

    fn view_sql(idx: &Index, name: &str) -> String {
        idx.conn
            .query_row(
                "SELECT sql FROM sqlite_temp_master WHERE name = ?1",
                [name],
                |r| r.get(0),
            )
            .unwrap()
    }

    #[test]
    fn with_floors_off_no_reader_runs_a_callback_per_row() {
        let dir = tempfile::tempdir().unwrap();
        let (vault, data) = (dir.path().join("vault"), dir.path().join("data"));
        create_dir_private(&vault).unwrap();
        create_dir_private(&data).unwrap();
        upgrade::ready(&data, &Vault::open(&vault).unwrap(), SystemClock.now()).unwrap();
        let off = Index::open(&data).unwrap();
        for view in ["visible_notes", "known", "shared_notes"] {
            let sql = view_sql(&off, view);
            assert!(!sql.contains("hidden("), "{view}: {sql}");
            assert!(!sql.contains("floored("), "{view}: {sql}");
        }
        #[cfg(debug_assertions)]
        {
            let on = off.with_floors(true).unwrap();
            assert!(view_sql(&on, "visible_notes").contains("hidden("));
            assert!(view_sql(&on, "shared_notes").contains("floored("));
        }
    }
}
