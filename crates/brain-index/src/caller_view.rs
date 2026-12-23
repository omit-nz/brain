//! What a caller sees of the notes. Every reader selects from the TEMP view `visible_notes`; it
//! hides a note by one scalar, `hidden(path, note)`, whose state is the caller's: the folders it
//! does not meet the floor of, the notes stamped above its tier. A writer's index hides nothing,
//! so its pass reads every note; one opened to read hides all a floor holds until a door says who
//! asks, a caller with `Index::as_caller` or the person with `Index::as_person`. A model sees no
//! note tagged `no-ai`, whether floors are on or off. Paths are compared by `brain_note::norm`,
//! never by SQL `LIKE`, which fails open on case, Unicode forms and the vault root.

use std::collections::HashSet;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use brain_note::floor::{Caller, Floor, Tier, caller_satisfies, strictest};
use brain_note::norm::{normalise, within};
use brain_note::{MAX_NOTE_BYTES, Skip, Split, kept_from_ai};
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
    /// Any tool while floors are off, as in every release: it meets every floor, as the person
    /// does, and is shown no note tagged `no-ai`.
    Model,
}

impl Asker {
    pub fn is_person(&self) -> bool {
        matches!(self, Asker::Person)
    }

    /// Whether no floor holds this asker back: the person, and any tool while floors are off.
    /// What is said only to whoever meets every floor is said to it; `no-ai` is not a floor.
    pub fn meets_every_floor(&self) -> bool {
        matches!(self, Asker::Person | Asker::Model)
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
            Asker::Model => {
                index.as_model();
                Ok(())
            }
        }
    }

    /// Whether this asker meets `floor`: the person always does, and a tool while floors are off.
    pub fn meets(&self, floor: &Floor) -> bool {
        self.meets_every_floor() || caller_satisfies(floor, self.caller())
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
    /// Whether a model is asking, whom a `no-ai` note is kept from.
    model: bool,
    /// For a model: the vault's folder, where a row is checked against its file, and whether the
    /// index was made under these rules.
    root: Option<PathBuf>,
    rules_now: bool,
}

pub(crate) type Shared = Arc<RwLock<Hidden>>;

impl Hidden {
    /// Whether the note with record id `note` at `path` is kept from the caller.
    fn hides(&self, path: &str, note: &str) -> bool {
        self.stamped_notes.contains(note) || held(&self.folders, &self.stamped_paths, path)
    }

    /// Holds `path` above the caller, as a stamp read afresh would.
    #[cfg(test)]
    pub(crate) fn stamped_paths_insert(&mut self, path: &str) {
        self.stamped_paths.insert(path.to_string());
    }

    /// Whether `no-ai` keeps the note at `path` from the caller, by its row: `no_ai`, and the size
    /// and time of the bytes it was made from. A tagged row does; an untagged one speaks only for
    /// those very bytes, read under these rules, so a tag written since the last pass holds at
    /// once. Any other row is judged by the file, and where brain cannot say where the vault is,
    /// by the row alone.
    fn kept_back(&self, path: &str, no_ai: bool, made: (Option<i64>, Option<i64>)) -> bool {
        if !self.model {
            return false;
        }
        if no_ai {
            return true;
        }
        // Where brain cannot say where the vault is, the row stands if these rules made it.
        let Some(root) = &self.root else {
            return !self.rules_now;
        };
        let at = root.join(path);
        // A row whose file is gone or cannot be looked at, or is a folder or a link now, is in
        // doubt: it may have been tagged before it went.
        // Looked at once: every untagged row a query meets comes here.
        let now = (std::fs::symlink_metadata(&at).ok())
            .filter(|m| m.is_file())
            .and_then(|m| crate::reindex::stat_of(&m).ok());
        let Some(now) = now else {
            return true;
        };
        if self.rules_now && made == (Some(now.0), Some(now.1)) {
            return false;
        }
        file_tagged(&at)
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

/// Whether the file at `at` says `no-ai`, or may: one that is there and cannot be read is held
/// back, and so is one that is not UTF-8, whose tag may be spelled another way; so are a link to
/// nothing, a pipe or a device, and a file larger than a note may be, none of which is read to
/// find out. Nothing at `at` holds no words, so it is not, and nor is a
/// folder.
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
    if !meta.is_file() || meta.len() > MAX_NOTE_BYTES {
        return true;
    }
    let mut bytes = Vec::new();
    // Bounded, since a file may grow once its size is read.
    let read = std::fs::File::open(at)
        .and_then(|file| file.take(MAX_NOTE_BYTES + 1).read_to_end(&mut bytes));
    read.is_err()
        || bytes.len() as u64 > MAX_NOTE_BYTES
        || std::str::from_utf8(&bytes).map_or(true, |text| kept_from_ai(&Split::parse(text)))
}

/// Registers `hidden`, `floored` and `kept_back` over `state`.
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
    let s = Arc::clone(state);
    conn.create_scalar_function("kept_back", 4, FunctionFlags::SQLITE_UTF8, move |ctx| {
        let h = s.read().unwrap_or_else(|e| e.into_inner());
        let (path, no_ai): (String, bool) = (ctx.get(0)?, ctx.get(1)?);
        Ok(h.kept_back(&path, no_ai, (ctx.get(2)?, ctx.get(3)?)))
    })?;
    Ok(())
}

/// The view every reader selects from. With floors off no row meets the floors' callback, and
/// a tagged note is still kept from a model.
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

    /// From now on this index answers a tool while floors are off: no floor or stamp holds it
    /// back, and it is shown no note tagged `no-ai`.
    pub fn as_model(&self) {
        let (root, rules_now) = self.model_sight_or_doubt();
        let mut h = self.hidden.write().unwrap_or_else(|e| e.into_inner());
        let floored = std::mem::take(&mut h.floored);
        *h = Hidden {
            floored,
            model: true,
            root,
            rules_now,
            ..Hidden::default()
        };
    }

    /// From now on this index also keeps every note tagged `no-ai` back, whoever it answers: for
    /// work whose outcome a model may read, such as which questions a recheck filled.
    pub fn keep_tagged_back(&self) {
        let (root, rules_now) = self.model_sight_or_doubt();
        let mut h = self.hidden.write().unwrap_or_else(|e| e.into_inner());
        h.model = true;
        h.root = root;
        h.rules_now = rules_now;
    }

    /// What judges a row for a model, as of now.
    fn model(&self) -> anyhow::Result<Hidden> {
        let (root, rules_now) = self.model_sight()?;
        Ok(Hidden {
            model: true,
            root,
            rules_now,
            ..Hidden::default()
        })
    }

    /// `model_sight`, or where it cannot be read, nothing that lets an untagged row stand: an
    /// open reads no more than it must, and a reader that fails later says so then.
    fn model_sight_or_doubt(&self) -> (Option<PathBuf>, bool) {
        self.model_sight().unwrap_or((None, false))
    }

    /// What a model's rows are checked by: the vault's folder, and whether the index was made
    /// under these rules.
    fn model_sight(&self) -> anyhow::Result<(Option<PathBuf>, bool)> {
        let root = self.vault_here()?.map(|(_, root)| root);
        let rules_now = self
            .conn
            .prepare_cached("SELECT 1 FROM main.meta WHERE key = 'rules' AND value = ?1")?
            .exists([brain_note::RULES.to_string()])?;
        Ok((root, rules_now))
    }

    /// Whether no folder and no note is kept from the caller this index answers by a floor or a
    /// stamp; `no-ai` is not one.
    pub fn hides_nothing(&self) -> bool {
        let h = self.hidden.read().unwrap_or_else(|e| e.into_inner());
        h.folders.is_empty() && h.stamped_notes.is_empty() && h.stamped_paths.is_empty()
    }

    /// Whether the caller reads what is at the vault path `rel`, a note indexed or not, or a
    /// folder. An index that cannot say is one that does not.
    pub fn sees(&self, rel: &str) -> bool {
        self.sees_frontmatter(rel) && self.tagged(rel).is_ok_and(|tagged| !tagged)
    }

    /// `sees` by the floors and the stamps alone, `no-ai` aside: for a door that says what is
    /// wrong with a note's frontmatter and quotes none of its words.
    pub fn sees_frontmatter(&self, rel: &str) -> bool {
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

    fn for_model(&self) -> bool {
        self.hidden.read().unwrap_or_else(|e| e.into_inner()).model
    }

    /// Whether `no-ai` keeps the caller from what is at `rel`: by its row as the view judges it,
    /// and by the file where the index holds none. An index that names no vault, as before its
    /// first pass, cannot find the file, so it is kept.
    pub(crate) fn tagged(&self, rel: &str) -> anyhow::Result<bool> {
        if !self.for_model() {
            return Ok(false);
        }
        // Read afresh: a door may ask long after the caller was applied.
        let h = self.model()?;
        let row: Option<(bool, Option<i64>, Option<i64>)> = self
            .conn
            .prepare_cached("SELECT no_ai, size, mtime_ns FROM main.notes WHERE path = ?1")?
            .query_row([rel], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional()?;
        Ok(match (row, &h.root) {
            (Some((no_ai, size, mtime)), _) => h.kept_back(rel, no_ai, (size, mtime)),
            (None, Some(root)) => file_tagged(&root.join(rel)),
            (None, None) => true,
        })
    }

    /// Whether a file a pass skipped for `why` is in doubt to a model, so neither named nor
    /// counted: one gone since, which may have been tagged before it went, a link, which is
    /// followed no more to look for a tag than to read it, and a room copy or an unread-ask slip,
    /// which repeats a post this index cannot judge by its tag.
    pub(crate) fn skip_in_doubt(&self, rel: &str, why: &str) -> anyhow::Result<bool> {
        if !self.for_model() {
            return Ok(false);
        }
        if [Skip::RoomCopy, Skip::Link]
            .iter()
            .any(|skip| skip.describe() == why)
        {
            return Ok(true);
        }
        let Some(root) = self.model()?.root else {
            return Ok(true);
        };
        Ok(std::fs::symlink_metadata(root.join(rel)).is_err())
    }

    /// Whether the note `id` is kept from a model by `no-ai`, whoever this index answers: as the
    /// view judges its row where the index holds it, else as the store last read it. One still
    /// recorded as here that the index does not hold, missed by a pass or passed over by it, may
    /// have been tagged since, so it is judged by its file, and kept once that is missed unless
    /// brain moved it to `aside`, whose file is then judged. None for an id neither holds, such as
    /// a room post no pass has read, which the caller judges.
    pub fn note_kept_from_ai(
        &self,
        id: &str,
        aside: Option<&Path>,
    ) -> anyhow::Result<Option<bool>> {
        let row: Option<(String, bool, Option<i64>, Option<i64>)> = self
            .conn
            .prepare_cached("SELECT path, no_ai, size, mtime_ns FROM main.notes WHERE note = ?1")?
            .query_row([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .optional()?;
        if let Some((path, no_ai, size, mtime)) = row {
            return Ok(Some(self.model()?.kept_back(&path, no_ai, (size, mtime))));
        }
        let record: Option<(String, bool, bool, bool)> = self
            .conn
            .prepare_cached("SELECT path, no_ai, here, missed > 0 FROM store.notes WHERE id = ?1")?
            .query_row([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .optional()?;
        let Some((path, no_ai, here, missed)) = record else {
            return Ok(None);
        };
        if no_ai || !here {
            return Ok(Some(no_ai));
        }
        let Some(root) = self.model()?.root else {
            return Ok(Some(true));
        };
        if !missed {
            return Ok(Some(file_tagged(&root.join(path))));
        }
        let moved = aside
            .map(|aside| root.join(aside))
            .filter(|at| at.is_file());
        Ok(Some(moved.is_none_or(|at| file_tagged(&at))))
    }

    /// Whether the gone note `id` is kept from the caller by `no-ai`: it has left the index, so
    /// the store says what it was.
    pub(crate) fn gone_tagged(&self, id: &str) -> anyhow::Result<bool> {
        Ok(self.for_model()
            && self
                .conn
                .prepare_cached("SELECT 1 FROM store.notes WHERE id = ?1 AND no_ai")?
                .exists([id])?)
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
    /// holds on the next one. With floors off it hides no folder and no stamped note, and a note
    /// tagged `no-ai` all the same.
    pub fn as_caller(&self, caller: Option<&Caller>) -> anyhow::Result<()> {
        self.judge(caller, &self.floors_in_force()?)
    }

    /// `as_caller` by the floors `force`, already read.
    pub(crate) fn judge(&self, caller: Option<&Caller>, force: &[InForce]) -> anyhow::Result<()> {
        if !self.floors {
            self.as_model();
            return Ok(());
        }
        // Whatever the floors, a caller is a model, and a model sees no `no-ai` note.
        self.keep_tagged_back();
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
