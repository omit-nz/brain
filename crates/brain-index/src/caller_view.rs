//! What a caller sees of the notes. Every reader selects from the TEMP view `visible_notes`; it
//! hides a note by one scalar, `hidden(path, note)`, whose state is the caller's: the folders it
//! does not meet the floor of, the notes stamped above its tier. A fresh index hides nothing, so
//! the pass that writes it and the person at a terminal read every note; a door that answers a
//! model calls `Index::as_caller` first. Paths are compared by `brain_note::norm`, never by SQL
//! `LIKE`, which fails open on case, Unicode forms and the vault root.

use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, RwLock};

use brain_note::floor::{Caller, Floor, Tier, caller_satisfies, strictest};
use brain_note::norm::{normalise, within};
use rusqlite::functions::FunctionFlags;
use rusqlite::{Connection, OptionalExtension};

use crate::Index;

/// Who is asking, as a door sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asker {
    /// The person at a terminal, who reads everything.
    Person,
    /// A tool the person connected.
    Tool(Caller),
    /// No id, a revoked one or one brain never minted: meets only the open floor.
    Unknown,
}

impl Asker {
    /// Has `index` answer as this asker: the one call every door makes before it reads.
    pub fn apply(&self, index: &Index) -> anyhow::Result<()> {
        match self {
            Asker::Person => {
                index.as_person();
                Ok(())
            }
            Asker::Tool(caller) => index.as_caller(Some(caller)),
            Asker::Unknown => index.as_caller(None),
        }
    }

    /// Whether this asker meets `floor`: the person always does.
    pub fn meets(&self, floor: &Floor) -> bool {
        self.is_person() || caller_satisfies(floor, self.caller())
    }

    pub fn is_person(&self) -> bool {
        matches!(self, Asker::Person)
    }

    /// The caller a floor judges: none for an unknown asker, and for the person, who is judged by
    /// no floor, too.
    pub fn caller(&self) -> Option<&Caller> {
        match self {
            Asker::Tool(caller) => Some(caller),
            _ => None,
        }
    }
}

/// The floor `floors` put on `rel`: the strictest of every folder it is in, the open floor where
/// there is none. For a reader that asks about many paths of one set of floors.
pub fn floor_among(floors: &[crate::floors::InForce], rel: &str) -> Floor {
    let Some(path) = normalise(Path::new(rel)) else {
        return Floor::owner_only();
    };
    let mut floor = Floor::open();
    for f in floors {
        let folder = normalise(Path::new(&f.folder)).unwrap_or_default();
        if within(&path, &folder) {
            floor = strictest(&floor, &f.floor);
        }
    }
    floor
}

/// What the registered scalars judge by, replaced whole by `as_caller`.
#[derive(Default)]
pub(crate) struct Hidden {
    /// Normalised folders the caller does not meet the floor of; `""` is the whole vault.
    folders: Vec<String>,
    /// Notes (by record id) and paths stamped above the caller.
    stamped_notes: HashSet<String>,
    stamped_paths: HashSet<String>,
    /// Every folder that has a floor, for the caller or not: a floored note is never shared.
    floored: Vec<String>,
    /// Every note and path with a stamp, for the caller or not: a stamped note is never shared.
    stamped_all_notes: HashSet<String>,
    stamped_all_paths: HashSet<String>,
}

pub(crate) type Shared = Arc<RwLock<Hidden>>;

fn under_any(folders: &[String], path: &str) -> bool {
    match normalise(Path::new(path)) {
        Some(path) => folders.iter().any(|f| within(&path, f)),
        // A path no normal form can be made of meets the strictest floor.
        None => !folders.is_empty(),
    }
}

/// Registers `hidden` and `floored` over `state` and makes `visible_notes`.
pub(crate) fn attach(conn: &Connection, state: &Shared) -> rusqlite::Result<()> {
    let s = Arc::clone(state);
    conn.create_scalar_function("hidden", 2, FunctionFlags::SQLITE_UTF8, move |ctx| {
        let h = s.read().unwrap_or_else(|e| e.into_inner());
        let (path, note): (String, String) = (ctx.get(0)?, ctx.get(1)?);
        Ok(h.stamped_notes.contains(&note)
            || h.stamped_paths.contains(&path)
            || under_any(&h.folders, &path))
    })?;
    let s = Arc::clone(state);
    conn.create_scalar_function("floored", 2, FunctionFlags::SQLITE_UTF8, move |ctx| {
        let h = s.read().unwrap_or_else(|e| e.into_inner());
        let (path, note): (String, String) = (ctx.get(0)?, ctx.get(1)?);
        Ok(under_any(&h.floored, &path)
            || h.stamped_all_notes.contains(&note)
            || h.stamped_all_paths.contains(&path))
    })?;
    conn.execute_batch(
        "CREATE TEMP VIEW visible_notes AS
         SELECT n.* FROM main.notes n WHERE NOT hidden(n.path, n.note)",
    )
}

impl Index {
    /// Every folder with a floor in force, and every stamp, for `floored`; read at open, so a
    /// share never meets a floored or stamped note whoever asks.
    pub(crate) fn load_floored(&self) -> anyhow::Result<()> {
        let folders = self
            .floors_in_force()?
            .into_iter()
            .map(|f| normalise(Path::new(&f.folder)).unwrap_or_default())
            .collect();
        let stamps = self.stamps()?;
        let mut h = self.hidden.write().unwrap_or_else(|e| e.into_inner());
        h.floored = folders;
        h.stamped_all_notes = stamps.0;
        h.stamped_all_paths = stamps.1;
        Ok(())
    }

    /// The notes and the paths that carry a stamp, of any tier.
    fn stamps(&self) -> anyhow::Result<(HashSet<String>, HashSet<String>)> {
        let (mut notes, mut paths) = (HashSet::new(), HashSet::new());
        let mut st = self.conn.prepare("SELECT key, kind FROM store.stamps")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        for row in rows {
            let (key, kind) = row?;
            if kind == "note" {
                notes.insert(key)
            } else {
                paths.insert(key)
            };
        }
        Ok((notes, paths))
    }

    /// From now on this index hides nothing, as a fresh one: the person at a terminal, or the
    /// daemon, is judged by no floor.
    pub fn as_person(&self) {
        let mut h = self.hidden.write().unwrap_or_else(|e| e.into_inner());
        *h = Hidden {
            floored: std::mem::take(&mut h.floored),
            stamped_all_notes: std::mem::take(&mut h.stamped_all_notes),
            stamped_all_paths: std::mem::take(&mut h.stamped_all_paths),
            ..Hidden::default()
        };
    }

    /// Whether the caller this index answers as may read what is at `rel`, a path in the vault:
    /// the note indexed there, or a file that is no note yet, judged by the folders it is in.
    pub fn may_see_path(&self, rel: &str) -> anyhow::Result<bool> {
        let note: Option<String> = self
            .conn
            .query_row("SELECT note FROM main.notes WHERE path = ?1", [rel], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(!self.hides(rel, note.as_deref().unwrap_or_default()))
    }

    /// The id of the note indexed at `rel`, a path in the vault.
    pub fn note_at(&self, rel: &str) -> anyhow::Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT note FROM main.notes WHERE path = ?1", [rel], |r| {
                r.get(0)
            })
            .optional()?)
    }

    /// Whether a stamp keeps the caller from what is at `rel`, one on the path or on the note
    /// indexed there, whatever floor its folders have: a room's floor is its resolver's to judge.
    pub fn stamp_hides(&self, rel: &str) -> anyhow::Result<bool> {
        let note: Option<String> = self
            .conn
            .prepare_cached("SELECT note FROM main.notes WHERE path = ?1")?
            .query_row([rel], |r| r.get(0))
            .optional()?;
        let h = self.hidden.read().unwrap_or_else(|e| e.into_inner());
        Ok(h.stamped_paths.contains(rel) || note.is_some_and(|id| h.stamped_notes.contains(&id)))
    }

    /// The highest stamp on what is at `rel`, on the path or on the note indexed there, whoever
    /// asks: what quotes it is read as at least that tier.
    pub fn stamp_at(&self, rel: &str) -> anyhow::Result<Option<Tier>> {
        let mut st = self.conn.prepare_cached(
            "SELECT tier FROM store.stamps
             WHERE key = ?1 OR key = (SELECT note FROM main.notes WHERE path = ?1)",
        )?;
        let tiers = st
            .query_map([rel], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(tiers.iter().filter_map(|t| Tier::parse(t)).max())
    }

    /// `may_see_path`, with a path the index cannot judge as one the caller may not read.
    pub fn sees(&self, rel: &str) -> bool {
        self.may_see_path(rel).unwrap_or(false)
    }

    /// Whether the caller this index answers as is kept from the note `id` at `path`.
    pub(crate) fn hides(&self, path: &str, id: &str) -> bool {
        let h = self.hidden.read().unwrap_or_else(|e| e.into_inner());
        h.stamped_notes.contains(id)
            || h.stamped_paths.contains(path)
            || under_any(&h.folders, path)
    }

    /// Whether `rel` is a folder or a path a floor guards, for whoever asks.
    pub fn is_floored(&self, rel: &str) -> bool {
        let h = self.hidden.read().unwrap_or_else(|e| e.into_inner());
        under_any(&h.floored, rel)
    }

    /// The floor in force at `rel`: the strictest of every folder's floor it is in, the open
    /// floor where there is none.
    pub fn floor_of(&self, rel: &str) -> anyhow::Result<Floor> {
        Ok(floor_among(&self.floors_in_force()?, rel))
    }

    /// From now on this index answers as `caller`: `None` is a caller brain cannot place, which
    /// meets only the open floor. Read afresh at each call, so a revoke or a tightened floor
    /// holds on the next one.
    pub fn as_caller(&self, caller: Option<&Caller>) -> anyhow::Result<()> {
        let folders = self
            .floors_in_force()?
            .into_iter()
            .filter(|f| !caller_satisfies(&f.floor, caller))
            .map(|f| normalise(Path::new(&f.folder)).unwrap_or_default())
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
                    paths.insert(key)
                };
            }
        }
        let all = self.stamps()?;
        let mut h = self.hidden.write().unwrap_or_else(|e| e.into_inner());
        h.folders = folders;
        h.stamped_notes = notes;
        h.stamped_paths = paths;
        h.stamped_all_notes = all.0;
        h.stamped_all_paths = all.1;
        Ok(())
    }
}
