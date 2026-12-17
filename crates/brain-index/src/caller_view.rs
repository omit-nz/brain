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
        if within(&path, &f.folder) {
            floor = strictest(&floor, &f.floor);
        }
    }
    floor
}

/// The notes, by record id, and the normalised paths that a set of stamps is on.
#[derive(Default)]
struct Stamped {
    notes: HashSet<String>,
    paths: HashSet<String>,
}

impl Stamped {
    /// Every spelling of a stamped path is that path, and a path no normal form can be made of
    /// is held once anything is.
    fn holds(&self, path: &str, note: &str) -> bool {
        self.notes.contains(note)
            || !self.paths.is_empty()
                && normalise(Path::new(path)).is_none_or(|p| self.paths.contains(&p))
    }
}

/// What the registered scalars judge by, replaced whole by `as_caller`.
#[derive(Default)]
pub(crate) struct Hidden {
    /// Normalised folders the caller does not meet the floor of; `""` is the whole vault.
    folders: Vec<String>,
    /// What is stamped above the caller.
    stamped: Stamped,
    /// Every folder that has a floor, for the caller or not: a floored note is never shared.
    floored: Vec<String>,
    /// Every stamp, for the caller or not: a stamped note is never shared.
    stamped_all: Stamped,
}

pub(crate) type Shared = Arc<RwLock<Hidden>>;

fn under_any(folders: &[String], path: &str) -> bool {
    if folders.is_empty() {
        return false;
    }
    match normalise(Path::new(path)) {
        Some(path) => folders.iter().any(|f| within(&path, f)),
        // A path no normal form can be made of meets the strictest floor.
        None => true,
    }
}

/// Registers `hidden` and `floored` over `state` and makes `visible_notes`.
pub(crate) fn attach(conn: &Connection, state: &Shared) -> rusqlite::Result<()> {
    let s = Arc::clone(state);
    conn.create_scalar_function("hidden", 2, FunctionFlags::SQLITE_UTF8, move |ctx| {
        let h = s.read().unwrap_or_else(|e| e.into_inner());
        let (path, note): (String, String) = (ctx.get(0)?, ctx.get(1)?);
        Ok(h.stamped.holds(&path, &note) || under_any(&h.folders, &path))
    })?;
    let s = Arc::clone(state);
    conn.create_scalar_function("floored", 2, FunctionFlags::SQLITE_UTF8, move |ctx| {
        let h = s.read().unwrap_or_else(|e| e.into_inner());
        let (path, note): (String, String) = (ctx.get(0)?, ctx.get(1)?);
        Ok(under_any(&h.floored, &path) || h.stamped_all.holds(&path, &note))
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
            .map(|f| f.folder)
            .collect();
        let (all, _) = self.stamps(None)?;
        let mut h = self.hidden.write().unwrap_or_else(|e| e.into_inner());
        h.floored = folders;
        h.stamped_all = all;
        Ok(())
    }

    /// Every stamp, and those above `mine`, the tier of the caller: none for no caller, above
    /// whom every stamp is.
    fn stamps(&self, mine: Option<Tier>) -> anyhow::Result<(Stamped, Stamped)> {
        let (mut all, mut above) = (Stamped::default(), Stamped::default());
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
            let higher = Tier::parse(&tier).is_none_or(|t| Some(t) > mine);
            let set = |s: &mut Stamped| {
                if kind == "note" {
                    s.notes.insert(key.clone());
                } else {
                    // An entry with no normal form stays in the set as one that matches
                    // nothing, so the paths are still judged and its note fails closed.
                    s.paths
                        .insert(normalise(Path::new(&key)).unwrap_or_default());
                }
            };
            set(&mut all);
            if higher {
                set(&mut above);
            }
        }
        Ok((all, above))
    }

    /// From now on this index hides nothing, as a fresh one: the person at a terminal, or the
    /// daemon, is judged by no floor.
    pub fn as_person(&self) {
        let mut h = self.hidden.write().unwrap_or_else(|e| e.into_inner());
        *h = Hidden {
            floored: std::mem::take(&mut h.floored),
            stamped_all: std::mem::take(&mut h.stamped_all),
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
        Ok(h.stamped.holds(rel, note.as_deref().unwrap_or_default()))
    }

    /// The highest stamp on what is at `rel`, on the path or on the note indexed there, whoever
    /// asks: what quotes it is read as at least that tier.
    pub fn stamp_at(&self, rel: &str) -> anyhow::Result<Option<Tier>> {
        let note = self.note_at(rel)?;
        let path = normalise(Path::new(rel));
        let mut st = self
            .conn
            .prepare_cached("SELECT key, kind, tier FROM store.stamps")?;
        let mut rows = st.query([])?;
        let mut highest = None;
        while let Some(row) = rows.next()? {
            let (key, kind): (String, String) = (row.get(0)?, row.get(1)?);
            let on_it = match kind.as_str() {
                "note" => note.as_deref() == Some(key.as_str()),
                // A path with no normal form meets the strictest stamp there is.
                _ => path.is_none() || normalise(Path::new(&key)) == path,
            };
            if on_it {
                highest = highest.max(Tier::parse(&row.get::<_, String>(2)?));
            }
        }
        Ok(highest)
    }

    /// `may_see_path`, with a path the index cannot judge as one the caller may not read.
    pub fn sees(&self, rel: &str) -> bool {
        self.may_see_path(rel).unwrap_or(false)
    }

    /// Whether the caller this index answers as is kept from the note `id` at `path`.
    pub(crate) fn hides(&self, path: &str, id: &str) -> bool {
        let h = self.hidden.read().unwrap_or_else(|e| e.into_inner());
        h.stamped.holds(path, id) || under_any(&h.folders, path)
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
            .map(|f| f.folder)
            .collect();
        let (all, above) = self.stamps(caller.map(|c| c.tier))?;
        let mut h = self.hidden.write().unwrap_or_else(|e| e.into_inner());
        h.folders = folders;
        h.stamped = above;
        h.stamped_all = all;
        Ok(())
    }
}
