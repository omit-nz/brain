//! What a caller sees of the notes. Every reader selects from the TEMP view `visible_notes`; it
//! hides a note by two scalars. `hidden(path, note)` judges by the caller: the folders it does not
//! meet the floor of, the notes stamped above its tier. `kept_back` keeps a note tagged `no-ai`
//! from a model, whether floors are on or off. A fresh index hides nothing, so the pass that
//! writes it and the person at a terminal read every note; a door that answers a model calls
//! `Index::as_model` or `Index::as_caller` first. Paths are compared by `brain_note::norm`, never
//! by SQL `LIKE`, which fails open on case, Unicode forms and the vault root.

use std::collections::HashSet;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use brain_note::floor::{Caller, Tier, caller_satisfies};
use brain_note::norm::{normalise, within};
use brain_note::{MAX_NOTE_BYTES, Split, kept_from_ai};
use rusqlite::functions::FunctionFlags;
use rusqlite::{Connection, OptionalExtension};

use crate::Index;

/// What the registered scalars judge by, set by `as_model` and `as_caller`.
#[derive(Default)]
pub(crate) struct Hidden {
    /// Normalised folders the caller does not meet the floor of; `""` is the whole vault.
    folders: Vec<String>,
    /// Notes (by record id) and normalised paths stamped above the caller.
    stamped_notes: HashSet<String>,
    stamped_paths: HashSet<String>,
    /// Every folder that has a floor, for the caller or not: a floored note is never shared.
    floored: Vec<String>,
    /// Set while a model is asking, whom a `no-ai` note is kept from.
    model: Option<Model>,
}

/// What a row is checked against for a model.
struct Model {
    /// The vault's folder, none where the index names no vault.
    root: Option<PathBuf>,
    /// Whether the index was made under the rules that read the tag as it is read now.
    rules_now: bool,
}

pub(crate) type Shared = Arc<RwLock<Hidden>>;

impl Hidden {
    /// Whether `no-ai` keeps the note at `path` from the caller, by its row: `no_ai`, and the size
    /// and time of the bytes it was made from. A tagged row does. An untagged one speaks only for
    /// those very bytes, read under these rules, so a tag written since the last pass holds at
    /// once; any other is judged by the file.
    fn kept_back(&self, path: &str, no_ai: bool, made: (Option<i64>, Option<i64>)) -> bool {
        let Some(model) = &self.model else {
            return false;
        };
        if no_ai {
            return true;
        }
        let Some(root) = &model.root else {
            return true;
        };
        let at = root.join(path);
        // A row whose file is gone or cannot be looked at, or is a folder or a link now, is in
        // doubt: it may have been tagged before it went. Looked at once: every untagged row a
        // query meets comes here.
        let now = (std::fs::symlink_metadata(&at).ok())
            .filter(|m| m.is_file())
            .and_then(|m| crate::reindex::stat_of(&m).ok());
        let Some(now) = now else {
            return true;
        };
        !(model.rules_now && made == (Some(now.0), Some(now.1))) && file_tagged(&at)
    }
}

/// Whether the file at `at` says `no-ai`, or may: one that is there and cannot be read is held
/// back, and so is one that is not UTF-8, whose tag may be spelled another way; so is a file larger
/// than a note may be, and so are a link to nothing, a pipe or a device, none of which is read to
/// find out. Nothing at `at` holds no words, so it is not, and nor is a folder.
pub fn file_tagged(at: &Path) -> bool {
    if std::fs::symlink_metadata(at).is_err_and(|e| e.kind() == ErrorKind::NotFound) {
        return false;
    }
    let Ok(meta) = std::fs::metadata(at) else {
        return true;
    };
    if meta.is_dir() {
        return false;
    }
    if !meta.is_file() {
        return true;
    }
    let mut bytes = Vec::new();
    // One byte past the most a note may hold, which tells a larger file without reading it all.
    let read = std::fs::File::open(at)
        .and_then(|file| file.take(MAX_NOTE_BYTES + 1).read_to_end(&mut bytes));
    read.is_err()
        || bytes.len() as u64 > MAX_NOTE_BYTES
        || std::str::from_utf8(&bytes).map_or(true, |text| kept_from_ai(&Split::parse(text)))
}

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

/// Registers `hidden`, `floored` and `kept_back` over `state`.
pub(crate) fn attach(conn: &Connection, state: &Shared) -> rusqlite::Result<()> {
    let s = Arc::clone(state);
    conn.create_scalar_function("hidden", 2, FunctionFlags::SQLITE_UTF8, move |ctx| {
        let h = s.read().unwrap_or_else(|e| e.into_inner());
        let (path, note): (String, String) = (ctx.get(0)?, ctx.get(1)?);
        Ok(h.stamped_notes.contains(&note) || held(&h.folders, &h.stamped_paths, &path))
    })?;
    let s = Arc::clone(state);
    conn.create_scalar_function("floored", 1, FunctionFlags::SQLITE_UTF8, move |ctx| {
        let h = s.read().unwrap_or_else(|e| e.into_inner());
        Ok(held(&h.floored, &HashSet::new(), &ctx.get::<String>(0)?))
    })?;
    let s = Arc::clone(state);
    conn.create_scalar_function("kept_back", 4, FunctionFlags::SQLITE_UTF8, move |ctx| {
        let h = s.read().unwrap_or_else(|e| e.into_inner());
        let (path, no_ai): (String, bool) = (ctx.get(0)?, ctx.get(1)?);
        Ok(h.kept_back(&path, no_ai, (ctx.get(2)?, ctx.get(3)?)))
    })?;
    Ok(())
}

/// The view every reader selects from. With floors off no row meets the floors' callback, and a
/// tagged note is still kept from a model.
pub(crate) fn view(floors: bool) -> &'static str {
    if floors {
        "CREATE TEMP VIEW visible_notes AS
         SELECT n.* FROM main.notes n
         WHERE NOT hidden(n.path, n.note)
           AND NOT kept_back(n.path, n.no_ai, n.size, n.mtime_ns)"
    } else {
        "CREATE TEMP VIEW visible_notes AS
         SELECT n.* FROM main.notes n WHERE NOT kept_back(n.path, n.no_ai, n.size, n.mtime_ns)"
    }
}

impl Index {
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

    /// From now on this index answers a model, which is shown no note tagged `no-ai`.
    pub fn as_model(&self) -> anyhow::Result<()> {
        let root: Option<String> = self
            .conn
            .query_row(
                "SELECT path FROM store.vaults
                 WHERE id = (SELECT value FROM main.meta WHERE key = 'vault')",
                [],
                |r| r.get(0),
            )
            .optional()?;
        let rules_now = self
            .conn
            .prepare("SELECT 1 FROM main.meta WHERE key = 'rules' AND value = ?1")?
            .exists([brain_note::RULES.to_string()])?;
        let model = Model {
            root: root.map(PathBuf::from),
            rules_now,
        };
        self.hidden.write().unwrap_or_else(|e| e.into_inner()).model = Some(model);
        Ok(())
    }

    /// Whether the gone note `id` is kept from the caller by `no-ai`: it has left the index, so
    /// the store says what it was.
    pub(crate) fn gone_tagged(&self, id: &str) -> anyhow::Result<bool> {
        let model = (self.hidden.read())
            .unwrap_or_else(|e| e.into_inner())
            .model
            .is_some();
        Ok(model
            && self
                .conn
                .prepare_cached("SELECT 1 FROM store.notes WHERE id = ?1 AND no_ai")?
                .exists([id])?)
    }

    /// From now on this index answers as `caller`: `None` is a caller brain cannot place, which
    /// meets only the open floor. Read afresh at each call, so a revoke or a tightened floor
    /// holds on the next one. With floors off it hides no folder and no stamped note, and a note
    /// tagged `no-ai` all the same.
    pub fn as_caller(&self, caller: Option<&Caller>) -> anyhow::Result<()> {
        // Whatever the floors, a caller is a model.
        self.as_model()?;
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
