//! What a caller sees of the notes. Every reader selects from the TEMP view `visible_notes`; it
//! hides a note by one scalar, `hidden(path, note)`, whose state is the caller's: the folders it
//! does not meet the floor of, the notes stamped above its tier. A writer's index hides nothing,
//! so its pass reads every note; one opened to read hides all a floor holds until a door says who
//! asks, a caller with `Index::as_caller` or the person with `Index::as_person`. Paths are compared
//! by `brain_note::norm`, never by SQL `LIKE`, which fails open on case, Unicode forms and the
//! vault root.

use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, RwLock};

use brain_note::floor::{Caller, Floor, Tier, caller_satisfies, strictest};
use brain_note::norm::{normalise, within};
use rusqlite::functions::FunctionFlags;
use rusqlite::{Connection, OptionalExtension};

use crate::Index;
use crate::floors::InForce;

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
    pub fn is_person(&self) -> bool {
        matches!(self, Asker::Person)
    }

    /// The connected tool asking; none for the person, or for one brain cannot place.
    pub fn caller(&self) -> Option<&Caller> {
        match self {
            Asker::Tool(caller) => Some(caller),
            _ => None,
        }
    }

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
}

/// What the registered scalars judge by, replaced by `as_caller` and `as_person`.
#[derive(Default)]
pub(crate) struct Hidden {
    /// Normalised folders the caller does not meet the floor of; `""` is the whole vault.
    folders: Vec<String>,
    /// Notes (by record id) and normalised paths stamped above the caller.
    stamped_notes: HashSet<String>,
    stamped_paths: HashSet<String>,
    /// Every folder that has a floor, for the caller or not: a floored note is never shared.
    floored: Vec<String>,
}

pub(crate) type Shared = Arc<RwLock<Hidden>>;

impl Hidden {
    /// Whether the note with record id `note` at `path` is kept from the caller.
    fn hides(&self, path: &str, note: &str) -> bool {
        self.stamped_notes.contains(note) || held(&self.folders, &self.stamped_paths, path)
    }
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

/// Registers `hidden` and `floored` over `state`.
pub(crate) fn attach(conn: &Connection, state: &Shared) -> rusqlite::Result<()> {
    let s = Arc::clone(state);
    conn.create_scalar_function("hidden", 2, FunctionFlags::SQLITE_UTF8, move |ctx| {
        let h = s.read().unwrap_or_else(|e| e.into_inner());
        let (path, note): (String, String) = (ctx.get(0)?, ctx.get(1)?);
        Ok(h.hides(&path, &note))
    })?;
    let s = Arc::clone(state);
    conn.create_scalar_function("floored", 1, FunctionFlags::SQLITE_UTF8, move |ctx| {
        let h = s.read().unwrap_or_else(|e| e.into_inner());
        Ok(held(&h.floored, &HashSet::new(), &ctx.get::<String>(0)?))
    })?;
    Ok(())
}

/// The view every reader selects from. With floors off it is the table itself, so no row meets a
/// callback that could not hide it.
pub(crate) fn view(floors: bool) -> &'static str {
    if floors {
        "CREATE TEMP VIEW visible_notes AS
         SELECT n.* FROM main.notes n WHERE NOT hidden(n.path, n.note)"
    } else {
        "CREATE TEMP VIEW visible_notes AS SELECT n.* FROM main.notes n"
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

    /// Reads every folder with a floor in force, for `floored`: at open, so a share never meets a
    /// floored note whoever asks, and again by a process that keeps its index open.
    pub fn load_floored(&self) -> anyhow::Result<()> {
        self.keep_floored(&self.floors_in_force()?);
        Ok(())
    }

    /// `load_floored` from floors already read.
    pub(crate) fn keep_floored(&self, force: &[InForce]) {
        self.hidden
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .floored = force.iter().map(|f| f.folder.clone()).collect();
    }

    pub(crate) fn hides(&self, path: &str, note: &str) -> bool {
        let h = self.hidden.read().unwrap_or_else(|e| e.into_inner());
        h.hides(path, note)
    }

    /// From now on this index answers the person at their own terminal, who reads every note.
    pub fn as_person(&self) {
        let mut h = self.hidden.write().unwrap_or_else(|e| e.into_inner());
        let floored = std::mem::take(&mut h.floored);
        *h = Hidden {
            floored,
            ..Hidden::default()
        };
    }

    /// Whether no folder and no note is kept from the caller this index answers.
    pub fn hides_nothing(&self) -> bool {
        let h = self.hidden.read().unwrap_or_else(|e| e.into_inner());
        h.folders.is_empty() && h.stamped_notes.is_empty() && h.stamped_paths.is_empty()
    }

    /// Whether the caller reads what is at the vault path `rel`, a note indexed or not, or a
    /// folder. An index that cannot say is one that does not.
    pub fn sees(&self, rel: &str) -> bool {
        let note = self
            .conn
            .query_row("SELECT note FROM main.notes WHERE path = ?1", [rel], |r| {
                r.get::<_, String>(0)
            })
            .optional();
        note.is_ok_and(|note| !self.hides(rel, &note.unwrap_or_default()))
            && self.stamped(rel).is_ok_and(|stamped| !stamped)
    }

    /// Whether a note stamped above the caller by its record is at `rel`, spelled another way.
    fn stamped(&self, rel: &str) -> anyhow::Result<bool> {
        let notes = {
            let h = self.hidden.read().unwrap_or_else(|e| e.into_inner());
            h.stamped_notes.clone()
        };
        let here = normalise(Path::new(rel));
        let mut st = self
            .conn
            .prepare("SELECT path FROM main.notes WHERE note = ?1")?;
        for note in &notes {
            for path in st.query_map([note], |r| r.get::<_, String>(0))? {
                // A path no normal form can be made of may be any note's.
                if here.is_none() || normalise(Path::new(&path?)) == here {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// The floor in force at `rel`: the strictest of every folder's floor it is in, the open
    /// floor where there is none, and owner only for a path no normal form can be made of.
    pub fn floor_of(&self, rel: &str) -> anyhow::Result<Floor> {
        let Some(path) = normalise(Path::new(rel)) else {
            return Ok(Floor::owner_only());
        };
        Ok(self
            .floors_in_force()?
            .iter()
            .filter(|f| within(&path, &f.folder))
            .fold(Floor::open(), |floor, f| strictest(&floor, &f.floor)))
    }

    /// Whether the vault folder `rel` is under a floor, whoever asks.
    pub fn is_floored(&self, rel: &str) -> bool {
        let h = self.hidden.read().unwrap_or_else(|e| e.into_inner());
        held(&h.floored, &HashSet::new(), rel)
    }

    /// From now on this index answers as `caller`: `None` is a caller brain cannot place, which
    /// meets only the open floor. Read afresh at each call, so a revoke or a tightened floor
    /// holds on the next one. With floors off it hides nothing from anyone.
    pub fn as_caller(&self, caller: Option<&Caller>) -> anyhow::Result<()> {
        self.judge(caller, &self.floors_in_force()?)
    }

    /// `as_caller` by the floors `force`, already read.
    pub(crate) fn judge(&self, caller: Option<&Caller>, force: &[InForce]) -> anyhow::Result<()> {
        if !self.floors {
            self.as_person();
            return Ok(());
        }
        let folders = force
            .iter()
            .filter(|f| !caller_satisfies(&f.floor, caller))
            .map(|f| f.folder.clone())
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
