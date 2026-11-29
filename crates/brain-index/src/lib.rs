//! The index: one SQLite file of notes, their text and links, rebuilt from the vault alone. Beside
//! it, two stores keep what the index cannot rebuild: the activity store (counts and gaps) and
//! what was said in past sessions.

pub mod activity;
pub mod db;
pub mod embed;
mod recent;
mod reindex;
mod search;
pub mod sessions;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use brain_note::{Entry, Kind, Note, Place, Vault, rel_key};
use rusqlite::{Connection, OptionalExtension};

pub use embed::{Embedded, HashEmbedder};
pub use reindex::Reindexed;
pub use search::{Found, Hit, Query, RERANK_FLOOR, Scope, is_gap};

pub struct Index {
    conn: Connection,
}

impl Index {
    pub fn open(path: &Path) -> anyhow::Result<Index> {
        Ok(Index {
            conn: db::open(path, db::INDEX_MIGRATIONS)?,
        })
    }

    /// Refuses to answer for `vault` from another vault's notes. An index that names no vault yet,
    /// as one from an older release does, answers until its next reindex.
    pub fn check(&self, vault: &Path) -> anyhow::Result<()> {
        let held: Option<String> = self
            .conn
            .query_row("SELECT value FROM meta WHERE key = 'vault'", [], |r| {
                r.get(0)
            })
            .optional()?;
        let vault = vault.canonicalize().unwrap_or_else(|_| vault.to_path_buf());
        match held {
            Some(held) if Path::new(&held) != vault => anyhow::bail!(
                "brain's index still holds {held}; it is being rebuilt for {} (or run `brain index`)",
                vault.display()
            ),
            _ => Ok(()),
        }
    }

    pub fn note_count(&self) -> anyhow::Result<usize> {
        let n: i64 = self
            .conn
            .query_row("SELECT count(*) FROM notes", [], |r| r.get(0))?;
        Ok(n as usize)
    }

    pub fn stats(&self) -> anyhow::Result<Stats> {
        let (notes, embedded, failed, pending, unidentified): (i64, i64, i64, i64, i64) =
            self.conn.query_row(
                "SELECT count(*),
                        count(*) FILTER (WHERE embedded = 1),
                        count(*) FILTER (WHERE embedded = -1),
                        count(*) FILTER (WHERE embedded = 0),
                        count(*) FILTER (WHERE note_uuid IS NULL)
                 FROM notes",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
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
            unidentified: unidentified as usize,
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
                "SELECT path FROM notes WHERE note_uuid = ?1",
                [id.to_string()],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// The indexed note `target` names, by id or by vault path; only notes the index holds,
    /// never another file in the vault.
    pub fn lookup(&self, target: &str) -> anyhow::Result<Option<Noted>> {
        let by = if uuid::Uuid::parse_str(target).is_ok() {
            "note_uuid"
        } else {
            "path"
        };
        Ok(self
            .conn
            .query_row(
                &format!("SELECT note_uuid, path, title FROM notes WHERE {by} = ?1"),
                [target],
                |r| {
                    Ok(Noted {
                        note_uuid: r.get::<_, Option<String>>(0)?.and_then(|u| u.parse().ok()),
                        path: r.get(1)?,
                        title: r.get(2)?,
                    })
                },
            )
            .optional()?)
    }

    /// `owner`'s kept notes whose review falls on or before `by`, oldest review first.
    pub fn due(&self, owner: &str, by: jiff::civil::Date) -> anyhow::Result<Vec<Due>> {
        let mut st = self.conn.prepare(
            "SELECT note_uuid, path, title, review, kind FROM notes
             WHERE place = 'kept' AND owner = ?1 AND review <= ?2
             ORDER BY review, path",
        )?;
        let rows = st.query_map([owner, &by.to_string()], |r| {
            Ok((
                r.get::<_, Option<String>>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (uuid, path, title, review, kind) = row?;
            out.push(Due {
                note_uuid: uuid.and_then(|u| u.parse().ok()),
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
        self.shown(KEPT, [], today, limit)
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
            &format!("{KEPT} AND n.review IS NULL AND (n.owner IS NULL OR n.owner = ?1)"),
            [owner],
            today,
            usize::MAX,
        )?;
        out.retain(|note| !overtaken.contains_key(note.path.as_str()));
        out.truncate(limit);
        Ok(out)
    }

    /// What waits in the inbox for `owner`: their notes, or nobody's, that still read as they
    /// were indexed, oldest said first and the undated last, and how many files the index has yet
    /// to read as they are. A note whose owner or frontmatter cannot be read reads as
    /// nobody's to sort, so it is never in either.
    pub fn inbox(
        &self,
        vault: &Vault,
        owner: &str,
        today: jiff::civil::Date,
    ) -> anyhow::Result<Inbox> {
        let mut st = self
            .conn
            .prepare("SELECT path, hash FROM notes WHERE place = 'inbox'")?;
        let indexed: HashMap<String, Vec<u8>> = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        let (mut read, mut unread) = (HashSet::new(), 0);
        for entry in vault.walk() {
            let Entry::Note {
                rel,
                place: Place::Inbox,
            } = entry
            else {
                continue;
            };
            let Ok(raw) = vault.read(&rel) else { continue };
            let key = rel_key(&rel);
            let now = Note::parse(&rel, &raw, Place::Inbox);
            if indexed
                .get(&key)
                .is_some_and(|hash| now.hash[..] == hash[..])
            {
                read.insert(key);
            } else if now.owner.is_none_or(|name| name == owner) {
                unread += 1;
            }
        }
        let mut waiting = self.shown(SORTABLE, [owner], today, usize::MAX)?;
        waiting.retain(|note| read.contains(&note.path));
        waiting.sort_by_key(|note| (note.said.is_none(), note.said, note.path.clone()));
        Ok(Inbox { waiting, unread })
    }

    /// How many notes wait in the inbox for `owner`, by the index and which of its files are
    /// still there: no note is read, for a caller with no time to read them.
    pub fn inbox_count(&self, root: &Path, owner: &str) -> anyhow::Result<usize> {
        let mut st = self
            .conn
            .prepare(&format!("SELECT n.path FROM notes n WHERE {SORTABLE}"))?;
        let mut count = 0;
        for path in st.query_map([owner], |r| r.get::<_, String>(0))? {
            count += usize::from(root.join(path?).is_file());
        }
        Ok(count)
    }

    fn shown(
        &self,
        only: &str,
        params: impl rusqlite::Params,
        today: jiff::civil::Date,
        limit: usize,
    ) -> anyhow::Result<Vec<Shown>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT n.note_uuid, n.path, n.title, n.kind, n.said, c.body, n.hash
             FROM notes n JOIN notes_content c ON c.id = n.id
             WHERE {only}"
        ))?;
        let rows = st.query_map(params, |r| {
            Ok(Shown {
                note_uuid: r.get::<_, Option<String>>(0)?.and_then(|u| u.parse().ok()),
                path: r.get(1)?,
                title: r.get(2)?,
                kind: Kind::parse(&r.get::<_, String>(3)?),
                said: recent::said(r.get::<_, Option<String>>(4)?.as_deref(), today),
                body: r.get(5)?,
                hash: r.get(6)?,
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
        let mut st = self.conn.prepare(
            "SELECT note_uuid, path, title, said FROM notes
             WHERE place = 'kept' AND owner = ?1 AND said IS NOT NULL",
        )?;
        let rows = st.query_map([owner], |r| {
            Ok((
                r.get::<_, Option<String>>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (uuid, path, title, said) = row?;
            let Some(said) = recent::said(Some(&said), today).filter(|d| *d >= since) else {
                continue;
            };
            out.push(Written {
                note_uuid: uuid.and_then(|u| u.parse().ok()),
                path,
                title,
                said,
            });
        }
        let named = self.named("notes", today)?;
        let overtaken = recent::overtakers(&named);
        out.retain(|w| !overtaken.contains_key(w.path.as_str()));
        out.sort_by(|a, b| b.said.cmp(&a.said).then_with(|| a.path.cmp(&b.path)));
        Ok(out)
    }
}

/// The inbox notes `?1` may keep or skip.
const SORTABLE: &str = "n.place = 'inbox' AND (n.owner IS NULL OR n.owner = ?1)";

/// The kept notes a person is shown: room posts apart.
const KEPT: &str = "n.place = 'kept' AND n.path NOT LIKE 'rooms/%'";

/// A note as it is shown to the person: its body is the indexed one, never read again.
#[derive(Debug, Clone)]
pub struct Shown {
    pub note_uuid: Option<uuid::Uuid>,
    pub path: String,
    pub title: String,
    pub kind: Kind,
    pub said: Option<jiff::civil::Date>,
    pub body: String,
    /// Of the whole file as indexed.
    pub hash: Vec<u8>,
}

/// What waits in a person's inbox.
#[derive(Debug)]
pub struct Inbox {
    pub waiting: Vec<Shown>,
    /// Files there that the index has not read as they are.
    pub unread: usize,
}

impl Inbox {
    pub fn count(&self) -> usize {
        self.waiting.len() + self.unread
    }
}

/// A kept note and the day it was written.
#[derive(Debug, Clone)]
pub struct Written {
    pub note_uuid: Option<uuid::Uuid>,
    pub path: String,
    pub title: String,
    pub said: jiff::civil::Date,
}

/// An indexed note, named.
#[derive(Debug, Clone)]
pub struct Noted {
    pub note_uuid: Option<uuid::Uuid>,
    pub path: String,
    pub title: String,
}

/// A kept note whose review has come.
#[derive(Debug, Clone)]
pub struct Due {
    pub note_uuid: Option<uuid::Uuid>,
    pub path: String,
    pub title: String,
    pub review: jiff::civil::Date,
    pub kind: Kind,
}

/// What the index holds, for `brain status`.
#[derive(Debug)]
pub struct Stats {
    pub notes: usize,
    pub embedded: usize,
    pub failed: usize,
    pub pending: usize,
    pub unidentified: usize,
    /// Skipped files and failed embeddings, counted by reason.
    pub skipped: BTreeMap<String, usize>,
    /// Memory copies not searched because they look like they hold a credential.
    pub withheld: Vec<String>,
    /// Another brain's reading rules built the index, and no pass has read it since.
    pub behind_rules: bool,
}
