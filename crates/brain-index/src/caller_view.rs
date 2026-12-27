//! What a caller sees of the notes. Every reader selects from the TEMP view `visible_notes`; it
//! hides a note by two scalars. `hidden(path, note)` judges by the caller: the folders it does not
//! meet the floor of, the notes stamped above its tier. `kept_back` keeps from a model what the
//! filters hold from one (`brain_note::FILTERS`), whether floors are on or off. A fresh index hides nothing, so the pass that
//! writes it and the person at a terminal read every note; a door that answers a model calls
//! `Index::as_model` or `Index::as_caller` first. Paths are compared by `brain_note::norm`, never
//! by SQL `LIKE`, which fails open on case, Unicode forms and the vault root.

use std::collections::{HashMap, HashSet};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use anyhow::Context;
use brain_note::floor::{Caller, Tier, caller_satisfies};
use brain_note::norm::{normalise, within};
use brain_note::{
    Audience, Entry, FILTERS, Filter, Skip, Split, Vault, any_held_from, held_from, look_under,
    matching, read_file, rel_key,
};
use rusqlite::functions::FunctionFlags;
use rusqlite::{Connection, OptionalExtension, Statement};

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
    /// Set while a model is asking, which the filters hold notes from.
    model: Option<Model>,
    /// The folder `check` last passed, which is where the vault is whatever the record says of
    /// where it was.
    pub(crate) asked: Option<PathBuf>,
}

/// What a row is checked against for a model.
struct Model {
    /// The vault's folder, none where the index names no vault.
    root: Option<PathBuf>,
    /// Whether the index was made under the rules that read the tag as it is read now.
    rules_now: bool,
}

pub(crate) type Shared = Arc<RwLock<Hidden>>;

/// Why a note is kept from a model.
enum Held {
    /// The filters that matched it.
    By(Vec<&'static Filter>),
    /// brain could not judge it.
    Unjudged(Unjudged),
}

/// Why brain could not judge what it keeps back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unjudged {
    NoVerdict,
    BadList,
    UnknownFilter,
    TooLarge,
    NotUtf8,
    Unreadable,
    Link,
}

/// What the filters keep from a model.
pub struct KeptBack {
    /// Each filter in `FILTERS`' order, with the paths it keeps back.
    pub by_filter: Vec<(&'static Filter, Vec<String>)>,
    /// What is kept back because brain could not judge it.
    pub unjudged: Vec<(String, Unjudged)>,
}

impl Hidden {
    /// Why the note at `path` is kept from the caller, by its row: the filters that
    /// matched, and the size and time of the bytes they read. A row they hold is kept. One they do
    /// not speaks only for those very bytes, read under these rules, so what is written since the
    /// last pass holds at once; any other is judged by the file.
    fn kept(
        &self,
        path: &str,
        filters: Option<&str>,
        made: (Option<i64>, Option<i64>),
    ) -> Option<Held> {
        let model = self.model.as_ref()?;
        if let held @ Some(_) = row_held(filters) {
            return held;
        }
        let Some(root) = self.asked.as_ref().or(model.root.as_ref()) else {
            return Some(Held::Unjudged(Unjudged::Unreadable));
        };
        // A row whose file is gone or cannot be looked at, is a folder or a link now, or is behind
        // a linked folder is in doubt: a filter may have come to match it before it went. Every row
        // of no filter that a query meets comes here.
        let now = (look_under(root, Path::new(path)).ok())
            .filter(|(_, meta)| meta.is_file())
            .and_then(|(at, meta)| Some((at, crate::reindex::stat_of(&meta).ok()?)));
        let Some((at, now)) = now else {
            return Some(Held::Unjudged(Unjudged::Unreadable));
        };
        if model.rules_now && made == (Some(now.0), Some(now.1)) {
            return None;
        }
        judge_words(&at)
    }
}

/// Why the filters kept with a row hold its note from a model. None are kept for a row no pass
/// has read under them, which every filter holds, as it does a list that cannot be read.
fn row_held(filters: Option<&str>) -> Option<Held> {
    let Some(names) = filters else {
        return Some(Held::Unjudged(Unjudged::NoVerdict));
    };
    // The list of nearly every row, told without parsing it.
    if names == "[]" {
        return None;
    }
    let Ok(names) = serde_json::from_str::<Vec<String>>(names) else {
        return Some(Held::Unjudged(Unjudged::BadList));
    };
    any_held_from(&names, Audience::Model).then(|| {
        let by: Vec<_> = (FILTERS.iter())
            .filter(|f| f.from == Audience::Model && names.iter().any(|n| n == f.name))
            .collect();
        if by.is_empty() {
            Held::Unjudged(Unjudged::UnknownFilter)
        } else {
            Held::By(by)
        }
    })
}

/// Whether the filters kept with a row are more than this brain can judge: a list it cannot read,
/// or one naming a filter it does not know.
fn beyond(names: &str) -> bool {
    serde_json::from_str::<Vec<String>>(names).map_or(true, |names| {
        names.iter().any(|n| FILTERS.iter().all(|f| f.name != n))
    })
}

/// Whether a row of `st`, which gives a path in column `at` and its filters in column `names`, is
/// of the note at `path`, by `brain_note::norm`, and keeps filters this brain cannot judge.
fn any_beyond(st: &mut Statement<'_>, at: usize, names: usize, path: &str) -> anyhow::Result<bool> {
    let wanted = normalise(Path::new(path));
    let mut rows = st.query([])?;
    while let Some(row) = rows.next()? {
        let kept: Option<String> = row.get(names)?;
        if kept.is_some_and(|kept| beyond(&kept))
            && normalise(Path::new(&row.get::<_, String>(at)?)) == wanted
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `Index::beyond_judging` asked of the record in the data folder `data`, for a door with no
/// index to ask. With no record there none is kept; one that cannot be read is an error.
pub fn record_beyond_judging(data: &Path, path: &str) -> anyhow::Result<bool> {
    let Some(conn) = crate::db::open_never_making(&data.join(crate::files::BRAIN))? else {
        return Ok(false);
    };
    let mut st = conn.prepare("SELECT * FROM notes")?;
    // A record from before the column keeps no list.
    let Ok(names) = st.column_index("filters") else {
        return Ok(false);
    };
    let at = st.column_index("path")?;
    any_beyond(&mut st, at, names, path)
}

/// Whether the filters kept with a row hold its note from a model.
fn filtered(filters: Option<&str>) -> bool {
    row_held(filters).is_some()
}

/// Whether a filter holds the file at `at` from a model, or may: one that is there and cannot be
/// read as a note's words is held back (`read_file`), a link to nothing or to a folder among them.
/// Nothing at `at` holds no words, so it is not, and nor is a folder.
pub fn file_held(at: &Path) -> bool {
    judge_file(at).is_some()
}

/// Why `file_held` holds the file at `at`.
fn judge_file(at: &Path) -> Option<Held> {
    match std::fs::symlink_metadata(at) {
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Ok(meta) if meta.is_dir() => None,
        _ => judge_words(at),
    }
}

/// Why a filter holds the words of the file at `at` from a model, or may: it does where they cannot
/// be read as a note's, so a file gone or replaced since it was looked at holds too.
fn judge_words(at: &Path) -> Option<Held> {
    let text = match read_file(at) {
        Ok(text) => text,
        Err(Skip::TooLarge(_)) => return Some(Held::Unjudged(Unjudged::TooLarge)),
        Err(Skip::NotUtf8) => return Some(Held::Unjudged(Unjudged::NotUtf8)),
        Err(_) => return Some(Held::Unjudged(Unjudged::Unreadable)),
    };
    let split = Split::parse(&text);
    let by: Vec<_> = matching(&split)
        .filter(|f| f.from == Audience::Model)
        .collect();
    (!by.is_empty()).then_some(Held::By(by))
}

impl KeptBack {
    fn add(&mut self, path: String, held: Option<Held>) {
        match held {
            None => {}
            Some(Held::Unjudged(why)) => self.unjudged.push((path, why)),
            Some(Held::By(by)) => {
                for (filter, paths) in &mut self.by_filter {
                    if by.iter().any(|f| f.name == filter.name) {
                        paths.push(path.clone());
                    }
                }
            }
        }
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

/// Registers `hidden`, `floored` and `kept_back` over `state`, and `filtered`, which judges a row's
/// filters alone, whoever asks.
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
        // Borrowed: the person's rows are let by with nothing copied.
        let path = ctx.get_raw(0).as_str()?;
        let filters = ctx.get_raw(1).as_str_or_null()?;
        Ok(h.kept(path, filters, (ctx.get(2)?, ctx.get(3)?)).is_some())
    })?;
    conn.create_scalar_function("filtered", 1, FunctionFlags::SQLITE_UTF8, |ctx| {
        Ok(filtered(ctx.get_raw(0).as_str_or_null()?))
    })?;
    Ok(())
}

/// The view every reader selects from. With floors off no row meets the floors' callback, and what
/// the filters hold is still kept from a model.
pub(crate) fn view(floors: bool) -> &'static str {
    if floors {
        "CREATE TEMP VIEW visible_notes AS
         SELECT n.* FROM main.notes n
         WHERE NOT hidden(n.path, n.note)
           AND NOT kept_back(n.path, n.filters, n.size, n.mtime_ns)"
    } else {
        "CREATE TEMP VIEW visible_notes AS
         SELECT n.* FROM main.notes n WHERE NOT kept_back(n.path, n.filters, n.size, n.mtime_ns)"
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

    /// The path and title of every indexed note, and of every note that left search while its
    /// file could not be read, whether it is a room post and whether it corrects a note. Left out
    /// are the notes above the caller's floors and those a filter is recorded to hold.
    pub(crate) fn every_name(&self) -> anyhow::Result<Vec<(String, String, bool, bool)>> {
        let mut st = self.conn.prepare(
            "SELECT path, title, path LIKE 'rooms/%', corrects FROM (
                 SELECT note, path, title, corrects IS NOT NULL AS corrects FROM main.notes
                 WHERE filters IS NULL OR NOT filtered(filters)
                 UNION ALL
                 SELECT value ->> '$.note', value ->> '$.path', value ->> '$.title',
                        value ->> '$.corrects'
                 FROM json_each((SELECT value FROM main.meta WHERE key = ?1)))
             WHERE NOT hidden(path, note)",
        )?;
        let names = st
            .query_map([crate::reindex::UNREAD], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })?
            .collect::<Result<_, _>>()?;
        Ok(names)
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

    /// What the filters keep from a model, judged as the doors that answer one judge. Nothing is
    /// written, and what this index answers stays as it was. Refused until a pass has read the
    /// vault where it is, since a listing of nothing would read as nothing kept back.
    pub fn kept_back(&self, vault: &Vault) -> anyhow::Result<KeptBack> {
        let read: Option<String> = self
            .conn
            .query_row(
                "SELECT v.path FROM main.meta m JOIN store.vaults v ON v.id = m.value
                 WHERE m.key = 'vault'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        let read = read.context("brain has not read your notes yet: run `brain index`")?;
        anyhow::ensure!(
            read == vault.root.to_string_lossy(),
            "your notes folder is at {} now and brain has not read it there: run `brain index`, \
             then ask again",
            vault.root.display()
        );
        std::fs::read_dir(&vault.root).with_context(|| {
            format!(
                "brain cannot list your notes folder {}",
                vault.root.display()
            )
        })?;
        let judge = Hidden {
            model: Some(self.model()?),
            asked: Some(vault.root.clone()),
            ..Hidden::default()
        };
        let mut kept = KeptBack {
            by_filter: FILTERS.iter().map(|f| (f, Vec::new())).collect(),
            unjudged: Vec::new(),
        };
        let mut st = self
            .conn
            .prepare("SELECT path, filters, size, mtime_ns FROM main.notes")?;
        let rows = st
            .query_map([], |r| {
                let made: (Option<i64>, Option<i64>) = (r.get(2)?, r.get(3)?);
                Ok((
                    r.get::<_, String>(0)?,
                    (r.get::<_, Option<String>>(1)?, made),
                ))
            })?
            .collect::<Result<HashMap<_, _>, _>>()?;
        for entry in vault.walk() {
            // What the walk skips is judged like any note, but for what it never opens: a link,
            // and a folder it cannot list, under which nothing is named. A link is one of these only
            // where it is named as a note or leads to a folder.
            let (rel, closed) = match entry {
                Entry::Note { rel, .. } => (rel, None),
                Entry::Skipped {
                    rel,
                    why: Skip::Link,
                } => {
                    let note = rel.extension().is_some_and(|e| e == "md");
                    if !note {
                        // Passed over only where it is known to lead to no folder.
                        match std::fs::metadata(vault.root.join(&rel)) {
                            Ok(meta) if !meta.is_dir() => continue,
                            Err(e)
                                if matches!(
                                    e.kind(),
                                    ErrorKind::NotFound | ErrorKind::NotADirectory
                                ) =>
                            {
                                continue;
                            }
                            _ => {}
                        }
                    }
                    (rel, Some(Unjudged::Link))
                }
                Entry::Skipped { rel, .. } => {
                    let folder = vault.root.join(&rel).is_dir();
                    (rel, folder.then_some(Unjudged::Unreadable))
                }
            };
            let path = rel_key(&rel);
            let held = match (closed, rows.get(&path)) {
                (Some(why), _) => Some(Held::Unjudged(why)),
                (None, Some((filters, made))) => judge.kept(&path, filters.as_deref(), *made),
                // No row speaks for this path, so the file is all there is.
                (None, None) => judge_file(&vault.root.join(&rel)),
            };
            kept.add(path, held);
        }
        Ok(kept)
    }

    /// Whether a row at `path`, by `brain_note::norm`, keeps filters this brain cannot judge.
    pub fn beyond_judging(&self, path: &str) -> anyhow::Result<bool> {
        let mut st = self
            .conn
            .prepare("SELECT path, filters FROM main.notes WHERE filters != '[]'")?;
        any_beyond(&mut st, 0, 1, path)
    }

    /// From now on this index answers a model, which is shown nothing the filters hold from one.
    pub fn as_model(&self) -> anyhow::Result<()> {
        let model = self.model()?;
        self.hidden.write().unwrap_or_else(|e| e.into_inner()).model = Some(model);
        Ok(())
    }

    /// What a row of this index is judged against for a model.
    fn model(&self) -> anyhow::Result<Model> {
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
        Ok(Model {
            // A vault whose path another took is at none.
            root: root.filter(|p| !p.is_empty()).map(PathBuf::from),
            rules_now,
        })
    }

    /// Whether a model is asking.
    fn answers_a_model(&self) -> bool {
        (self.hidden.read())
            .unwrap_or_else(|e| e.into_inner())
            .model
            .is_some()
    }

    /// Whether a filter keeps a gone note from the caller: it has left the index, so `filters` is
    /// what the store says matched it.
    pub(crate) fn gone_filtered(&self, filters: Option<&str>) -> bool {
        self.answers_a_model() && filtered(filters)
    }

    /// What whoever this index answers is given of `read`, the text of a note's file or why there
    /// is none: a model is given nothing of words a filter holds from one, nor of a file that could
    /// not be read to tell.
    pub fn given<E>(&self, read: Result<String, E>) -> Option<Result<String, E>> {
        let held = self.answers_a_model()
            && (read.as_ref()).map_or(true, |text| held_from(&Split::parse(text), Audience::Model));
        (!held).then_some(read)
    }

    /// From now on this index answers as `caller`: `None` is a caller brain cannot place, which
    /// meets only the open floor. Read afresh at each call, so a revoke or a tightened floor
    /// holds on the next one. With floors off it hides no folder and no stamped note, and what the
    /// filters hold all the same.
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
