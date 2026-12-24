//! What a caller sees of the notes. Every reader selects from the TEMP view `visible_notes`; it
//! hides a note by one scalar, `hidden(path, note)`, whose state is the caller's: the folders it
//! does not meet the floor of, the notes stamped above its tier. A fresh index hides nothing, so
//! the pass that writes it and the person at a terminal read every note; a door that answers a
//! model calls `Index::as_caller` first. Paths are compared by `brain_note::norm`, never by SQL
//! `LIKE`, which fails open on case, Unicode forms and the vault root. `Index::leave_out` hides
//! notes by what they hold in the same place, so what is left out is never matched or counted.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use brain_note::floor::{Caller, Tier, caller_satisfies};
use brain_note::norm::{normalise, within};
use jiff::civil::Date;
use rusqlite::Connection;
use rusqlite::functions::FunctionFlags;

use crate::{Index, recent};

/// What the registered scalars judge by, replaced whole by `as_caller`.
#[derive(Default)]
pub(crate) struct Hidden {
    /// Normalised folders the caller does not meet the floor of; `""` is the whole vault.
    folders: Vec<String>,
    /// Notes (by record id) and normalised paths stamped above the caller.
    stamped_notes: HashSet<String>,
    stamped_paths: HashSet<String>,
    /// Every folder that has a floor, for the caller or not: a floored note is never shared.
    floored: Vec<String>,
    /// Notes (by record id) `leave_out` left out.
    left_out: HashSet<String>,
    /// The frontmatter ids those hold.
    left_out_ids: HashSet<String>,
    /// Paths of notes whose history one of those shares.
    shadowed: HashSet<String>,
}

pub(crate) type Shared = Arc<RwLock<Hidden>>;

/// Whether `path` is under one of `folders` or is one of `paths`, both held in normal form.
fn held(folders: &[String], paths: &HashSet<String>, path: &str) -> bool {
    if folders.is_empty() && paths.is_empty() {
        return false;
    }
    match normalise(Path::new(path)) {
        Some(path) => paths.contains(&path) || folders.iter().any(|f| within(&path, f)),
        // A path no normal form can be made of meets the strictest floor.
        None => true,
    }
}

/// Registers `hidden` and `floored` over `state`.
pub(crate) fn attach(conn: &Connection, state: &Shared) -> rusqlite::Result<()> {
    let s = Arc::clone(state);
    conn.create_scalar_function("hidden", 2, FunctionFlags::SQLITE_UTF8, move |ctx| {
        let h = s.read().unwrap_or_else(|e| e.into_inner());
        let (path, note): (String, String) = (ctx.get(0)?, ctx.get(1)?);
        Ok(h.left_out.contains(&note)
            || h.stamped_notes.contains(&note)
            || held(&h.folders, &h.stamped_paths, &path))
    })?;
    let s = Arc::clone(state);
    conn.create_scalar_function("floored", 1, FunctionFlags::SQLITE_UTF8, move |ctx| {
        let h = s.read().unwrap_or_else(|e| e.into_inner());
        Ok(held(&h.floored, &HashSet::new(), &ctx.get::<String>(0)?))
    })?;
    Ok(())
}

/// An index dropped with `leave_out`'s snapshot open empties the log once it has let go: a pass
/// that dropped a note meanwhile could not, and its words would stay in it. It waits for no one,
/// since whoever holds the log then empties it in turn.
impl Drop for Index {
    fn drop(&mut self) {
        if self.conn.is_autocommit() {
            return;
        }
        // Each is a best effort: the next pass that drops a note empties the log too.
        let _ = self.conn.execute_batch("ROLLBACK");
        let _ = self.conn.busy_timeout(Duration::ZERO);
        let _ = self
            .conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
    }
}

/// The view every reader selects from. With nothing to hide it is the table itself, so no row
/// meets a callback that could not hide it.
pub(crate) fn view(hides: bool) -> &'static str {
    if hides {
        "CREATE TEMP VIEW visible_notes AS
         SELECT n.* FROM main.notes n WHERE NOT hidden(n.path, n.note)"
    } else {
        "CREATE TEMP VIEW visible_notes AS SELECT n.* FROM main.notes n"
    }
}

impl Index {
    /// From now on this index answers as though no note `kept` judges by its path and indexed
    /// hash were there, nor any note that corrects or supersedes one (`recent::kept_with`): none
    /// of them is matched, counted, ranked, named or resolved. Every read from here until the
    /// index is dropped is of the notes judged here, whatever a pass writes meanwhile, so
    /// nothing is to be written through it.
    pub fn leave_out(&self, today: Date, kept: impl Fn(&str, &[u8]) -> bool) -> anyhow::Result<()> {
        // Never committed: the snapshot ends with the connection.
        self.conn.execute_batch("BEGIN")?;
        // A database joins the snapshot at its first read, so the store is read here and not
        // after the notes are judged.
        self.conn
            .query_row("SELECT max(rowid) FROM store.notes", [], |_| Ok(()))?;
        let (mut ids, mut marked) = (HashMap::new(), HashSet::new());
        {
            let mut st = self
                .conn
                .prepare("SELECT path, note, hash, frontmatter_id FROM visible_notes")?;
            let mut rows = st.query([])?;
            while let Some(r) = rows.next()? {
                let path: String = r.get(0)?;
                if kept(&path, r.get_ref(2)?.as_blob()?) {
                    marked.insert(path.clone());
                }
                let held_as = (r.get::<_, String>(1)?, r.get::<_, Option<String>>(3)?);
                ids.insert(path, held_as);
            }
        }
        // Read before anything is hidden, so names resolve over every note.
        let notes = self.declarations("visible_notes", today)?;
        let (held, shadowed) = recent::kept_with(&notes, &marked);
        {
            let mut h = self.hidden.write().unwrap_or_else(|e| e.into_inner());
            for path in marked.iter().map(String::as_str).chain(held) {
                if let Some((note, id)) = ids.get(path) {
                    h.left_out.insert(note.clone());
                    h.left_out_ids.extend(id.clone());
                }
            }
            h.shadowed.extend(shadowed.into_iter().map(String::from));
        }
        self.conn
            .execute_batch(&format!("DROP VIEW temp.visible_notes; {}", view(true)))?;
        Ok(())
    }

    /// Whether the note at `path` is indexed from the bytes `hash` is of, left out or not.
    pub fn has_read(&self, path: &str, hash: &[u8]) -> anyhow::Result<bool> {
        let mut st = self
            .conn
            .prepare_cached("SELECT 1 FROM main.notes WHERE path = ?1 AND hash = ?2")?;
        Ok(st.exists(rusqlite::params![path, hash])?)
    }

    /// Whether a note left out holds the frontmatter id `id`.
    pub(crate) fn left_out_holds(&self, id: &str) -> bool {
        let h = self.hidden.read().unwrap_or_else(|e| e.into_inner());
        h.left_out_ids.contains(id)
    }

    /// Whether a note left out corrects or supersedes the one at `path`, directly or through
    /// others, or replaces what that one does: a new correction of it would replace a note this
    /// index's reader never saw.
    pub fn shadows_left_out(&self, path: &str) -> bool {
        let h = self.hidden.read().unwrap_or_else(|e| e.into_inner());
        h.shadowed.contains(path)
    }

    /// Whether the index holds a note under the folder `key`, in normal form.
    pub(crate) fn holds_under(&self, key: &str) -> anyhow::Result<bool> {
        let under = [key.to_string()];
        let mut st = self.conn.prepare("SELECT path FROM main.notes")?;
        for path in st.query_map([], |r| r.get::<_, String>(0))? {
            if held(&under, &HashSet::new(), &path?) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Every folder with a floor in force, for `floored`; read at open, so a share never meets a
    /// floored note whoever asks.
    pub(crate) fn load_floored(&self) -> anyhow::Result<()> {
        let folders = self
            .floors_in_force()?
            .into_iter()
            .map(|f| f.folder)
            .collect();
        self.hidden
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .floored = folders;
        Ok(())
    }

    /// From now on this index answers as `caller`: `None` is a caller brain cannot place, which
    /// meets only the open floor. Read afresh at each call, so a revoke or a tightened floor
    /// holds on the next one. With floors off it hides nothing from anyone.
    pub fn as_caller(&self, caller: Option<&Caller>) -> anyhow::Result<()> {
        if !self.floors {
            return Ok(());
        }
        let folders = self
            .floors_in_force()?
            .into_iter()
            .filter(|f| !caller_satisfies(&f.floor, caller))
            .map(|f| f.folder)
            .collect();
        let rank = |tier: &str| Tier::parse(tier).map(|t| t as i32).unwrap_or(i32::MAX);
        let mine = caller.map_or(-1, |c| c.tier as i32);
        let (mut notes, mut paths) = (HashSet::new(), HashSet::new());
        let mut st = self
            .conn
            .prepare("SELECT key, kind, tier FROM store.stamps")?;
        let rows = st.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        for row in rows {
            let (key, kind, tier) = row?;
            if rank(&tier) > mine {
                if kind == "note" {
                    notes.insert(key)
                } else {
                    // An entry with no normal form stays in the set as one that matches
                    // nothing, so the paths are still judged and its note fails closed.
                    paths.insert(normalise(Path::new(&key)).unwrap_or_default())
                };
            }
        }
        let mut h = self.hidden.write().unwrap_or_else(|e| e.into_inner());
        h.folders = folders;
        h.stamped_notes = notes;
        h.stamped_paths = paths;
        Ok(())
    }
}
