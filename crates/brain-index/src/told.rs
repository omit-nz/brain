//! What a command is told, written to the record. Each method is one immediate transaction, and
//! one that would change nothing writes nothing.

use std::path::Path;

use anyhow::Context;
use brain_note::mark;
use brain_note::{Note, Status, Vault, rel_key};
use brain_platform::fs::file_id;
use jiff::Timestamp;
use jiff::civil::Date;
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use uuid::Uuid;

use crate::reindex::{insert, new_vault_at, stat, words_hash};
use crate::store::Store;
use crate::vaults::{self, Recognised};

/// A note a command wrote, and what it was told with it.
pub struct Made<'a> {
    pub rel: &'a Path,
    pub id: Uuid,
    /// Of the bytes brain wrote.
    pub hash: [u8; 32],
    pub status: Option<Status>,
    /// The record this note corrects.
    pub corrects: Option<Uuid>,
}

/// Whether the person kept a note from the inbox or skipped it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sorted {
    Kept,
    Skipped,
}

impl Sorted {
    pub fn as_str(self) -> &'static str {
        match self {
            Sorted::Kept => "kept",
            Sorted::Skipped => "skipped",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
    CopyOf,
    Corrects,
    Supersedes,
}

impl Link {
    pub fn parse(s: &str) -> Option<Link> {
        [Link::CopyOf, Link::Corrects, Link::Supersedes]
            .into_iter()
            .find(|l| l.as_str() == s)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Link::CopyOf => "copy_of",
            Link::Corrects => "corrects",
            Link::Supersedes => "supersedes",
        }
    }
}

/// Meta key set by a save, so older gaps are searched again.
const RECHECK: &str = "recheck.owed";

impl Store {
    fn write<T>(
        &mut self,
        change: impl FnOnce(&Transaction<'_>) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let out = change(&tx)?;
        tx.commit()?;
        Ok(out)
    }

    /// The home source of the vault the folder is.
    fn home(&self, vault: &Vault) -> anyhow::Result<i64> {
        let id = self
            .vault_here(&vault.root)?
            .context("brain holds no record of this notes folder yet")?;
        Ok(self.conn.query_row(
            "SELECT id FROM sources WHERE vault = ?1 AND kind = 'home'",
            [id],
            |r| r.get(0),
        )?)
    }

    /// Records that brain made the note, making its record from the file when no pass has yet,
    /// and the vault's row when the folder is one brain has none of yet.
    pub fn saved(
        &mut self,
        vault: &Vault,
        made: &Made<'_>,
        now: Timestamp,
        today: Date,
    ) -> anyhow::Result<()> {
        let raw = vault
            .read(made.rel)
            .map_err(|why| anyhow::anyhow!("{}: {}", made.rel.display(), why.describe()))?;
        let note = Note::parse(made.rel, &raw, vault.layout.place(made.rel));
        let path = vault.root.join(made.rel);
        let (size, mtime_ns) = stat(&path)?;
        let file = file_id(&path).ok().flatten();
        let rel = rel_key(made.rel);
        let (id, at) = (made.id.to_string(), now.to_string());
        let remark = self.write(|tx| {
            let (home, remark) = match vaults::look(tx, "main", &vault.root)? {
                // A moved vault is followed by the writer.
                Recognised::Known(home) | Recognised::Rebind(home) => (home, None),
                Recognised::New { id: named } => new_vault_at(tx, "main", &vault.root, named)?,
                Recognised::Ask(doubt) => {
                    return Err(vaults::Doubted(vaults::question(&vault.root, &doubt)).into());
                }
            };
            let source: i64 = tx.query_row(
                "SELECT id FROM sources WHERE vault = ?1 AND kind = 'home'",
                [home],
                |r| r.get(0),
            )?;
            if !held(tx, &id)? {
                // The command saw this path free, so a record still here is of a file now gone.
                tx.execute(
                    "UPDATE notes SET missed = 1
                     WHERE source = ?1 AND path = ?2 AND here = 1 AND missed = 0",
                    params![source, rel],
                )?;
                let new = insert(
                    tx,
                    ("main", "command"),
                    source,
                    made.id,
                    &rel,
                    &note,
                    (size, mtime_ns, file),
                    today,
                    &at,
                )?;
                anyhow::ensure!(new, "no record could be made for {rel}");
            }
            tx.execute(
                "UPDATE notes SET made_hash = ?1 WHERE id = ?2",
                params![&made.hash[..], id],
            )?;
            if let Some(status) = made.status {
                set_status(tx, &id, status, today, &at)?;
            }
            if let Some(target) = made.corrects {
                link(tx, &id, Link::Corrects, &target.to_string(), &at)?;
            }
            tx.execute(
                "INSERT OR REPLACE INTO meta(key, value) VALUES (?1, ?2)",
                params![RECHECK, at],
            )?;
            Ok(remark)
        })?;
        if let Some(mark) = remark {
            // Best effort: a mark that stays as it was is said by a pass.
            let _ = mark::write(&vault.root, &mark);
        }
        Ok(())
    }

    /// The hash of what brain last wrote the note as, when brain made it.
    pub fn made_hash(&self, id: &Uuid) -> anyhow::Result<Option<[u8; 32]>> {
        let hash: Option<Vec<u8>> = self.column(id, "made_hash")?;
        Ok(hash.and_then(|h| h.try_into().ok()))
    }

    fn column<T: rusqlite::types::FromSql>(&self, id: &Uuid, name: &str) -> anyhow::Result<T> {
        self.conn
            .query_row(
                &format!("SELECT {name} FROM notes WHERE id = ?1"),
                [id.to_string()],
                |r| r.get(0),
            )
            .optional()?
            .with_context(|| format!("brain has no record {id}"))
    }

    /// Who the record says owns the note.
    pub fn owner_of(&self, id: &Uuid) -> anyhow::Result<Option<String>> {
        self.column(id, "owner")
    }

    /// The paths of the records in `vault` the person has confirmed.
    pub fn confirmed_paths(
        &self,
        vault: &Vault,
    ) -> anyhow::Result<std::collections::HashSet<String>> {
        let source = self.home(vault)?;
        let mut q = self.conn.prepare(
            "SELECT path FROM notes WHERE source = ?1 AND here = 1 AND confirmed IS NOT NULL",
        )?;
        let paths = q
            .query_map([source], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(paths)
    }

    /// Whether a save is owed a search of the older gaps, which this takes.
    pub fn take_recheck(&mut self) -> anyhow::Result<bool> {
        Ok(self
            .conn
            .execute("DELETE FROM meta WHERE key = ?1", [RECHECK])?
            > 0)
    }

    pub fn set_status(
        &mut self,
        id: &Uuid,
        status: Status,
        today: Date,
        now: Timestamp,
    ) -> anyhow::Result<()> {
        let (id, at) = (id.to_string(), now.to_string());
        self.write(|tx| {
            must_hold(tx, &id)?;
            set_status(tx, &id, status, today, &at)
        })
    }

    pub fn set_kept(&mut self, id: &Uuid, sorted: Sorted, now: Timestamp) -> anyhow::Result<()> {
        let (id, at) = (id.to_string(), now.to_string());
        self.write(|tx| {
            must_hold(tx, &id)?;
            let changed = tx.execute(
                "UPDATE notes SET kept = ?1 WHERE id = ?2 AND kept IS NOT ?1",
                params![sorted.as_str(), id],
            )?;
            told(tx, &id, &at, changed)
        })
    }

    /// The person says the note's words are true: `note` is the file as they were shown it. A
    /// command sets the words itself, a restore's gap or not.
    pub fn confirm(
        &mut self,
        id: &Uuid,
        note: &Note,
        me: &str,
        today: Date,
        review: Date,
        now: Timestamp,
    ) -> anyhow::Result<()> {
        let (id, at) = (id.to_string(), now.to_string());
        let (today, review) = (today.to_string(), review.to_string());
        let words = words_hash(note);
        self.write(|tx| {
            must_hold(tx, &id)?;
            tx.execute(
                "UPDATE notes SET confirmed = ?1, confirmed_for = ?1, confirmed_hash = ?2,
                        review = ?3, owner = coalesce(owner, ?4)
                 WHERE id = ?5",
                params![today, &words[..], review, me, id],
            )?;
            tx.execute(
                "INSERT OR REPLACE INTO confirmed_words(note, title, body) VALUES (?1, ?2, ?3)",
                params![id, note.title, note.body],
            )?;
            told(tx, &id, &at, 1)
        })
    }

    /// Records that `from` repeats, corrects or replaces `to`.
    pub fn link(
        &mut self,
        from: &Uuid,
        kind: Link,
        to: &Uuid,
        now: Timestamp,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(from != to, "a note cannot be linked to itself");
        let (from, to, at) = (from.to_string(), to.to_string(), now.to_string());
        self.write(|tx| {
            must_hold(tx, &from)?;
            must_hold(tx, &to)?;
            link(tx, &from, kind, &to, &at)
        })
    }

    /// Records the person's no to `newer` replacing `older`. It is of the pair, so it turns a
    /// supersedes row either way round. Their latest word stands: a link after it accepts the
    /// pair again.
    pub fn refuse(&mut self, newer: &Uuid, older: &Uuid, now: Timestamp) -> anyhow::Result<()> {
        anyhow::ensure!(newer != older, "a note cannot be linked to itself");
        let (newer, older, at) = (newer.to_string(), older.to_string(), now.to_string());
        self.write(|tx| {
            must_hold(tx, &newer)?;
            must_hold(tx, &older)?;
            let turned = tx.execute(
                &format!(
                    "UPDATE supersessions SET \"by\" = 'command', state = 'refused', at = ?3
                     WHERE {PAIR} AND (state <> 'refused' OR \"by\" <> 'command')"
                ),
                params![newer, older, at],
            )?;
            let made = tx.execute(
                &format!(
                    "INSERT INTO supersessions(from_note, to_note, kind, \"by\", state, at)
                     SELECT ?1, ?2, 'supersedes', 'command', 'refused', ?3
                     WHERE NOT EXISTS (SELECT 1 FROM supersessions WHERE {PAIR})"
                ),
                params![newer, older, at],
            )?;
            told(tx, &newer, &at, turned + made)
        })
    }
}

fn held(tx: &Transaction<'_>, id: &str) -> anyhow::Result<bool> {
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM notes WHERE id = ?1)",
        [id],
        |r| r.get(0),
    )?)
}

fn must_hold(tx: &Transaction<'_>, id: &str) -> anyhow::Result<()> {
    anyhow::ensure!(held(tx, id)?, "brain has no record {id}");
    Ok(())
}

/// A history row for what a command changed, none when it changed nothing.
fn told(tx: &Transaction<'_>, id: &str, at: &str, changed: usize) -> anyhow::Result<()> {
    if changed > 0 {
        tx.execute(
            "INSERT INTO history(note, at, what, who) VALUES (?1, ?2, 'told', 'command')",
            params![id, at],
        )?;
    }
    Ok(())
}

fn set_status(
    tx: &Transaction<'_>,
    id: &str,
    status: Status,
    today: Date,
    at: &str,
) -> anyhow::Result<()> {
    let changed = tx.execute(
        "UPDATE notes SET status = ?1, status_at = ?2 WHERE id = ?3 AND status IS NOT ?1",
        params![status.as_str(), today.to_string(), id],
    )?;
    told(tx, id, at, changed)
}

/// The supersedes rows of the pair `?1` and `?2`, either way round.
const PAIR: &str = "kind = 'supersedes'
    AND ((from_note = ?1 AND to_note = ?2) OR (from_note = ?2 AND to_note = ?1))";

fn link(tx: &Transaction<'_>, from: &str, kind: Link, to: &str, at: &str) -> anyhow::Result<()> {
    // A refusal is of the pair, so one named the other way round gives way to this link too.
    let lifted = tx.execute(
        "DELETE FROM supersessions
         WHERE from_note = ?2 AND to_note = ?1 AND kind = ?3 AND state = 'refused'",
        params![from, to, kind.as_str()],
    )?;
    let changed = lifted
        + tx.execute(
            "INSERT INTO supersessions(from_note, to_note, kind, \"by\", state, at)
         VALUES (?1, ?2, ?3, 'command', 'accepted', ?4)
         ON CONFLICT(from_note, to_note, kind) DO UPDATE SET state = 'accepted', at = ?4
         WHERE state <> 'accepted'",
            params![from, to, kind.as_str(), at],
        )?;
    told(tx, from, at, changed)
}
