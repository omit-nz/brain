//! The floors a vault's folders declare, as the store records them. A floor file is only a
//! request: the floor in force is the stricter of the file and what the person accepted, a file
//! changed since a pass last saw it reads as owner only until the next pass, and a floor file no
//! accepted record names is owner only until accepted. A file gone since the pass is judged as
//! the pass saw it, until the next one. A place brain cannot read may hold any floor: it is owner
//! only, and a pass forgets nothing under it. Nothing here writes a floor file.
//!
//! The store knows a folder by its key, the form `brain_note::norm` compares, so every spelling
//! of it is one record; the disk is read through the folders as the walk finds them.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use anyhow::Context;
use brain_note::Vault;
use brain_note::floor::{self, FILE, Floor, Tier};
use brain_note::norm::{normalise, within};
use brain_platform::fs::{Changed, changed, keeps_times};
use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};

use crate::Index;
use crate::store::Store;

/// A floor file larger than this is not read: it is owner only.
const MAX_FILE: u64 = 64 * 1024;

/// A folder's key (empty for the root), and the floor in force for it and what is under it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InForce {
    pub folder: String,
    pub floor: Floor,
}

/// What a floor file says as it stands on disk; no floor for one brain cannot read, which is
/// owner only.
pub(crate) struct File {
    pub(crate) hash: Vec<u8>,
    pub(crate) floor: Option<Floor>,
}

/// How a folder's floor file has come apart from what the person accepted for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drift {
    /// A floor file, and no record of an accepted floor for the folder.
    Unaccepted,
    /// The file asks for another floor, or holds another id.
    Changed,
    /// The file is gone; the record holds.
    Removed,
    /// A link, too large, not a floor file, folders of one name whose files differ, or in a
    /// place brain cannot read.
    Unreadable,
    /// The folder is gone; the record holds for what was in it.
    Gone,
}

pub(crate) fn read_file(folder: &Path) -> Option<File> {
    let file = folder.join(FILE);
    let meta = fs::symlink_metadata(&file).ok()?;
    if meta.file_type().is_symlink() || meta.len() > MAX_FILE {
        let hash = Sha256::digest(format!("unreadable:{}", meta.len()).as_bytes()).to_vec();
        return Some(File { hash, floor: None });
    }
    let Ok(bytes) = fs::read(&file) else {
        return Some(File {
            hash: Sha256::digest(b"unreadable").to_vec(),
            floor: None,
        });
    };
    let floor = std::str::from_utf8(&bytes)
        .ok()
        .and_then(|text| floor::parse(text).ok());
    Some(File {
        hash: Sha256::digest(&bytes).to_vec(),
        floor,
    })
}

/// The floor file of one key. A case sensitive disk may hold several folders of one key; files
/// that differ are owner only, whichever is the looser.
fn read_key(folders: &[PathBuf]) -> Option<File> {
    let mut files = folders.iter().filter_map(|f| read_file(f));
    let first = files.next()?;
    Some(if files.all(|f| f.hash == first.hash) {
        first
    } else {
        File {
            hash: Sha256::digest(b"differ").to_vec(),
            floor: None,
        }
    })
}

/// The folder whose key is `key`, spelled as the disk has it; none where it is gone.
fn on_disk(root: &Path, key: &str) -> Option<String> {
    let mut names: Vec<String> = Vec::new();
    let mut at = root.to_path_buf();
    for part in key.split('/').filter(|p| !p.is_empty()) {
        let found = fs::read_dir(&at).ok()?.flatten().find(|e| {
            e.file_type().is_ok_and(|t| t.is_dir())
                && self::key(&e.file_name().to_string_lossy()) == part
        })?;
        names.push(found.file_name().to_string_lossy().into_owned());
        at = found.path();
    }
    Some(names.join("/"))
}

/// A folder with no normal form is keyed as the whole vault, which fails closed.
fn key(folder: &str) -> String {
    normalise(Path::new(folder)).unwrap_or_default()
}

pub(crate) fn list(l: &Option<Vec<String>>) -> Option<String> {
    l.as_ref()
        .map(|l| serde_json::to_string(l).unwrap_or_default())
}

fn unlist(text: Option<String>) -> Option<Vec<String>> {
    text.and_then(|t| serde_json::from_str(&t).ok())
}

pub(crate) fn floor_of(
    tier: Option<String>,
    providers: Option<String>,
    people: Option<String>,
    id: Option<String>,
) -> Floor {
    match tier.as_deref().and_then(Tier::parse) {
        Some(tier) => Floor {
            tier: Some(tier),
            providers: unlist(providers),
            people: unlist(people),
            id,
        },
        None => Floor::owner_only(),
    }
}

/// A folder as a walk found it, by its place under the root as the disk spells it.
struct Walked {
    rel: String,
    /// Its times, taken before anything in it was read; none where the walk could not read it
    /// through.
    seen: Option<Changed>,
    /// Whether it holds a floor file.
    holds: bool,
}

/// What a walk found of floor files, by key.
#[derive(Default)]
struct Found {
    /// The folders holding a floor file.
    folders: BTreeMap<String, Vec<PathBuf>>,
    /// The places the walk could not read, for any reason but that nothing is there.
    unread: BTreeSet<String>,
    walked: Vec<Walked>,
}

/// A walk of `dir`, at `rel` under the root, adding what it finds to `out`. It skips what the
/// vault walk skips, dot folders and underscore folders, and enters no link.
fn walk(dir: &Path, rel: &str, out: &mut Found) {
    // Before anything in it is read, so a change made meanwhile moves it.
    let mut seen = changed(dir).ok();
    let holds = match fs::symlink_metadata(dir.join(FILE)) {
        Ok(_) => {
            let at = out.folders.entry(key(rel)).or_default();
            at.push(dir.to_path_buf());
            true
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Err(_) => {
            out.unread.insert(key(rel));
            seen = None;
            false
        }
    };
    let listed = fs::read_dir(dir).map(|entries| {
        entries
            .map(|entry| {
                let entry = entry?;
                Ok((entry.file_name(), entry.file_type()?.is_dir(), entry.path()))
            })
            .collect::<io::Result<Vec<_>>>()
    });
    match listed {
        Ok(Ok(entries)) => {
            for (name, is_dir, path) in entries {
                let text = name.to_string_lossy();
                if !is_dir || text.starts_with('.') || text.starts_with('_') {
                    continue;
                }
                // The record cannot spell this name, so this folder is walked at every read.
                if name.to_str().is_none() {
                    seen = None;
                }
                let rel = if rel.is_empty() {
                    text.into_owned()
                } else {
                    format!("{rel}/{text}")
                };
                walk(&path, &rel, out);
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => return,
        // Not opened, or not read through.
        _ => {
            out.unread.insert(key(rel));
            seen = None;
        }
    }
    out.walked.push(Walked {
        rel: rel.to_string(),
        seen,
        holds,
    });
}

/// The floor files under `root`.
fn find_floors(root: &Path) -> Found {
    let mut out = Found::default();
    walk(root, "", &mut out);
    out
}

/// The folder at `rel` under `root`, part by part: a path Windows gives whole takes no `/`.
fn below(root: &Path, rel: &str) -> PathBuf {
    let parts = rel.split('/').filter(|p| !p.is_empty());
    parts.fold(root.to_path_buf(), |at, part| at.join(part))
}

/// A folder's times as one word, to be compared with what they were.
fn stamp(seen: Changed) -> String {
    format!("{}:{}", seen.modified_ns, seen.changed_ns)
}

/// A folder's row of the last walk: its stamp, and whether it holds a floor file.
type Recorded = (Option<String>, bool);

/// The walk recorded for `vault`, by folder as the disk spells it, a parent before what is under
/// it.
fn last_walk(conn: &Connection, vault: &str) -> anyhow::Result<BTreeMap<String, Recorded>> {
    let mut st = conn.prepare("SELECT folder, stamp, holds FROM floor_walk WHERE vault = ?1")?;
    let rows = st.query_map([vault], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Writes down each folder a walk begun at `at_ns` saw, for the reads until the next pass, where
/// that differs from what is recorded. A folder whose times cannot be trusted is recorded with
/// none, and walked at every read: one changed as late as the walk began, or on a disk that does
/// not keep them.
fn record_walk(
    conn: &Connection,
    vault: &str,
    root: &Path,
    walked: &[Walked],
    at_ns: i128,
) -> anyhow::Result<()> {
    let seen: BTreeMap<String, Recorded> = walked
        .iter()
        .map(|folder| {
            let trusted = folder.seen.filter(|seen| {
                seen.settled(at_ns) && keeps_times(&below(root, &folder.rel)).unwrap_or(false)
            });
            (folder.rel.clone(), (trusted.map(stamp), folder.holds))
        })
        .collect();
    if seen == last_walk(conn, vault)? {
        return Ok(());
    }
    conn.execute("DELETE FROM store.floor_walk WHERE vault = ?1", [vault])?;
    let mut st = conn.prepare(
        "INSERT INTO store.floor_walk(vault, folder, stamp, holds) VALUES (?1, ?2, ?3, ?4)",
    )?;
    for (folder, (stamp, holds)) in seen {
        st.execute(params![vault, folder, stamp, holds])?;
    }
    Ok(())
}

/// Every folder the store holds a floor file or a record for in `vault`, by key.
fn recorded(conn: &Connection, vault: &str) -> anyhow::Result<BTreeSet<String>> {
    let mut st = conn.prepare(
        "SELECT folder FROM floor_seen WHERE vault = ?1
         UNION SELECT folder FROM floor_paths WHERE vault = ?1",
    )?;
    let rows = st.query_map([vault], |r| r.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The folders other than `key` of `vault` that hold `floor`'s id at another floor.
pub(crate) fn held_elsewhere(
    conn: &Connection,
    vault: &str,
    key: &str,
    floor: &Floor,
) -> anyhow::Result<Vec<String>> {
    let Some(id) = &floor.id else {
        return Ok(Vec::new());
    };
    let same: Option<bool> = conn
        .query_row(
            "SELECT tier IS ?2 AND providers IS ?3 AND people IS ?4
             FROM floors_accepted WHERE id = ?1",
            params![
                id,
                floor.tier.map(Tier::as_str),
                list(&floor.providers),
                list(&floor.people)
            ],
            |r| r.get(0),
        )
        .optional()?;
    if same != Some(false) {
        return Ok(Vec::new());
    }
    let mut st = conn.prepare(
        "SELECT DISTINCT folder FROM floor_paths
         WHERE id = ?1 AND NOT (vault = ?2 AND folder = ?3) ORDER BY folder",
    )?;
    let rows = st.query_map(params![id, vault, key], |r| r.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The refusal of a floor with no id, or one whose id `others` holds at another floor.
pub(crate) fn refuse_held(
    floor: &Floor,
    others: impl FnOnce() -> anyhow::Result<Vec<String>>,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        floor.id.is_some(),
        "the floor file holds no id; use brain floor set"
    );
    let others = others()?;
    let named = |f: &String| match f.as_str() {
        "" => ".".to_string(),
        f => f.replace(char::is_control, " "),
    };
    anyhow::ensure!(
        others.is_empty(),
        "the floor file there holds the id of {}, accepted at another floor, and accepting it here would change that; `brain floor set` gives this folder a floor of its own",
        others.iter().map(named).collect::<Vec<_>>().join(", ")
    );
    Ok(())
}

/// The floors accepted for the folder `key`, each with the id it is recorded under.
pub(crate) fn floor_records(
    conn: &Connection,
    vault: &str,
    key: &str,
) -> anyhow::Result<Vec<Floor>> {
    let mut st = conn.prepare(
        "SELECT a.tier, a.providers, a.people, a.id FROM floor_paths p
         JOIN floors_accepted a ON a.id = p.id
         WHERE p.vault = ?1 AND p.folder = ?2",
    )?;
    let rows = st.query_map(params![vault, key], |r| {
        Ok(floor_of(r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Writes down `file` as the floor file of the folder `key`, as a pass does.
fn see(conn: &Connection, vault: &str, key: &str, file: File) -> anyhow::Result<()> {
    let File { hash, floor } = file;
    let floor = floor.unwrap_or_else(Floor::owner_only);
    let before: Option<Option<String>> = conn
        .query_row(
            "SELECT id FROM store.floor_seen WHERE vault = ?1 AND folder = ?2",
            params![vault, key],
            |r| r.get(0),
        )
        .optional()?;
    // A file's id binds a folder to the record only where nothing had seen the folder: one moved
    // or copied since keeps its floor, one already waiting to be accepted waits for its own yes,
    // and a hand edit cannot borrow a looser record.
    let new = before.is_none();
    // The row keeps the id the folder was first seen under, no id included, so every later pass
    // reads the same edit the same way.
    let held = before.unwrap_or_else(|| floor.id.clone());
    conn.execute(
        "INSERT INTO store.floor_seen(vault, folder, hash, id, tier, providers, people)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(vault, folder) DO UPDATE SET hash = excluded.hash, id = excluded.id,
             tier = excluded.tier, providers = excluded.providers, people = excluded.people",
        params![
            vault,
            key,
            hash,
            held,
            floor.tier.map(Tier::as_str),
            list(&floor.providers),
            list(&floor.people),
        ],
    )?;
    if let (Some(id), true) = (&floor.id, new) {
        conn.execute(
            "INSERT OR IGNORE INTO store.floor_paths(vault, id, folder)
             SELECT ?1, id, ?3 FROM store.floors_accepted WHERE id = ?2",
            params![vault, id, key],
        )?;
    }
    Ok(())
}

impl Index {
    /// The vault id and folder this index answers for, once a pass has named them.
    pub(crate) fn vault_here(&self) -> anyhow::Result<Option<(String, std::path::PathBuf)>> {
        Ok(self
            .conn
            .query_row(
                "SELECT v.id, v.path FROM store.vaults v
                 WHERE v.id = (SELECT value FROM main.meta WHERE key = 'vault')",
                [],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?
            .map(|(id, path)| (id, path.into())))
    }

    /// Records the floor files the vault holds now, and for each one an accepted record names the
    /// folder it is at. A file no longer there is forgotten; the accepted record is not.
    pub fn refresh_floors(&self, vault: &Vault, at: Timestamp) -> anyhow::Result<()> {
        let Some((id, _)) = self.vault_here()? else {
            return Ok(());
        };
        let found = find_floors(&vault.root);
        let tx = self.conn.unchecked_transaction()?;
        let mut kept = HashSet::new();
        for (folder, disk) in &found.folders {
            let Some(file) = read_key(disk) else {
                continue;
            };
            kept.insert(folder.clone());
            see(&tx, &id, folder, file)?;
        }
        let stale: Vec<String> = {
            let mut st = tx.prepare("SELECT folder FROM store.floor_seen WHERE vault = ?1")?;
            st.query_map([&id], |r| r.get(0))?
                .collect::<Result<Vec<String>, _>>()?
        };
        // What could not be read has not gone, so its row stays.
        let gone = |f: &String| !kept.contains(f) && !found.unread.iter().any(|u| within(f, u));
        for folder in stale.into_iter().filter(gone) {
            tx.execute(
                "DELETE FROM store.floor_seen WHERE vault = ?1 AND folder = ?2",
                params![id, folder],
            )?;
        }
        record_walk(&tx, &id, &vault.root, &found.walked, at.as_nanosecond())?;
        tx.commit()?;
        self.load_floored()
    }

    /// The vault this index answers for, which a floor's record is kept under.
    fn here(&self) -> anyhow::Result<(String, PathBuf)> {
        self.vault_here()?
            .context("the index has not seen this vault yet; run `brain index`")
    }

    /// The floor the person accepted for `folder`, if any, whatever its file says now.
    pub fn accepted_floor(&self, folder: &str) -> anyhow::Result<Option<Floor>> {
        let (vault, _) = self.here()?;
        let records = floor_records(&self.conn, &vault, &key(folder))?;
        Ok(records.into_iter().reduce(|a, b| floor::strictest(&a, &b)))
    }

    /// The floor `folder`'s file asks for as it stands: what the person is shown before they
    /// accept it. Folders of one name whose files differ ask for no one floor.
    pub fn floor_file(&self, vault: &Vault, folder: &str) -> anyhow::Result<Floor> {
        let found = find_floors(&vault.root);
        let mut texts = found
            .folders
            .get(&key(folder))
            .into_iter()
            .flatten()
            .map(|f| fs::read_to_string(f.join(FILE)));
        let text = texts
            .next()
            .context("no floor file there")?
            .context("no floor file there")?;
        anyhow::ensure!(
            texts.all(|t| t.is_ok_and(|t| t == text)),
            "{folder} names folders whose floor files differ"
        );
        Ok(floor::parse(&text)?)
    }

    /// The folders other than `folder` that hold `floor`'s id at another floor. The record of an
    /// id is one floor, so writing this one from `folder` would change theirs.
    pub fn held_elsewhere(&self, folder: &str, floor: &Floor) -> anyhow::Result<Vec<String>> {
        let (vault, _) = self.here()?;
        held_elsewhere(&self.conn, &vault, &key(folder), floor)
    }

    /// Refuses a floor for `folder` with no id, or whose record other folders hold at another
    /// floor: what the person says of one folder changes no other.
    pub fn refuse_shared_id(&self, folder: &str, floor: &Floor) -> anyhow::Result<()> {
        refuse_held(floor, || self.held_elsewhere(folder, floor))
    }

    /// Sees, as a pass would, the folders that hold `id` and nothing has seen yet. What the person
    /// then says of one folder does not reach them as newcomers: each is bound to the record as it
    /// stood, or waits to be accepted itself.
    pub fn see_copies(&self, vault: &Vault, id: &str) -> anyhow::Result<()> {
        let (vault_id, _) = self.here()?;
        let tx = self.conn.unchecked_transaction()?;
        for (folder, disk) in &find_floors(&vault.root).folders {
            let seen: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM store.floor_seen WHERE vault = ?1 AND folder = ?2)",
                params![vault_id, folder],
                |r| r.get(0),
            )?;
            let file = read_key(disk)
                .filter(|file| file.floor.as_ref().and_then(|f| f.id.as_deref()) == Some(id));
            if let (false, Some(file)) = (seen, file) {
                see(&tx, &vault_id, folder, file)?;
            }
        }
        Ok(tx.commit()?)
    }

    /// Whether `accept` would take the floor file `folder` holds: it has an id, and no other
    /// folder holds that id at another floor.
    pub fn accept_takes(&self, folder: &str) -> anyhow::Result<bool> {
        let (_, root) = self.here()?;
        let found = find_floors(&root);
        let file = found.folders.get(&key(folder)).and_then(|at| read_key(at));
        match file.and_then(|file| file.floor) {
            Some(floor) if floor.id.is_some() => {
                Ok(self.held_elsewhere(folder, &floor)?.is_empty())
            }
            _ => Ok(false),
        }
    }

    /// Whether the floor accepted for `folder` may be forgotten: the folder is gone, and the
    /// index holds no note from it. Until a pass drops them, the floor is what hides them.
    pub fn may_forget(&self, folder: &str) -> anyhow::Result<()> {
        let gone = key(folder);
        anyhow::ensure!(
            self.floor_drift()?
                .iter()
                .any(|(f, how)| *how == Drift::Gone && key(f) == gone),
            "{folder} is not a folder that is gone"
        );
        anyhow::ensure!(
            !self.holds_under(&gone)?,
            "the index still holds notes from {folder}, which its floor keeps back; run `brain index`, then `brain floor accept` again"
        );
        Ok(())
    }

    /// The person forgets what they accepted for a folder that is gone. The record of its id
    /// stays, so the folder brought back, or found where it was moved, has its floor again.
    pub fn forget_floor(&self, folder: &str) -> anyhow::Result<()> {
        self.may_forget(folder)?;
        let gone = key(folder);
        let (vault, _) = self.here()?;
        let tx = self.conn.unchecked_transaction()?;
        for sql in [
            "DELETE FROM store.floor_paths WHERE vault = ?1 AND folder = ?2",
            "DELETE FROM store.floor_seen WHERE vault = ?1 AND folder = ?2",
        ] {
            tx.execute(sql, params![vault, gone])?;
        }
        tx.commit()?;
        self.load_floored()
    }

    /// The person accepts `shown`, the floor they were shown for `folder`: its id names the
    /// record, which holds this floor from now on and every folder the id is seen at, and takes
    /// the place of what was accepted for `folder` before. No file is read for it, so what is
    /// recorded is what was on the screen. A floor with no id is refused, and so is one whose
    /// record another folder holds at another floor.
    pub fn accept_floor(&self, vault: &Vault, folder: &str, shown: &Floor) -> anyhow::Result<()> {
        anyhow::ensure!(
            Path::new(folder)
                .components()
                .all(|c| matches!(c, Component::Normal(_))),
            "{folder} is not a folder of the vault"
        );
        if let Some(id) = &shown.id {
            self.see_copies(vault, id)?;
        }
        self.refuse_shared_id(folder, shown)?;
        let id = shown.id.as_deref().context("the floor holds no id")?;
        let tier = shown.tier.context("the floor holds no tier")?;
        let (vault_id, _) = self.here()?;
        let key = key(folder);
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO store.floors_accepted(id, tier, providers, people)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET tier = excluded.tier, providers = excluded.providers,
                                           people = excluded.people",
            params![
                id,
                tier.as_str(),
                list(&shown.providers),
                list(&shown.people)
            ],
        )?;
        tx.execute(
            "DELETE FROM store.floor_paths WHERE vault = ?1 AND folder = ?2 AND id != ?3",
            params![vault_id, key, id],
        )?;
        tx.execute(
            "INSERT OR IGNORE INTO store.floor_paths(vault, id, folder) VALUES (?1, ?2, ?3)",
            params![vault_id, id, key],
        )?;
        // What the person accepts is read afresh, whatever id the folder was held under. Only
        // this folder is: a pass over the others would forget what the index may still hold.
        tx.execute(
            "DELETE FROM store.floor_seen WHERE vault = ?1 AND folder = ?2",
            params![vault_id, key],
        )?;
        let found = find_floors(&vault.root);
        if let Some(file) = found.folders.get(&key).and_then(|at| read_key(at)) {
            see(&tx, &vault_id, &key, file)?;
        }
        tx.commit()?;
        self.load_floored()
    }

    /// The folders whose floor file is not what the person accepted, in order, each named as the
    /// disk spells it (its key once it is gone). Empty before a pass has named the vault.
    pub fn floor_drift(&self) -> anyhow::Result<Vec<(String, Drift)>> {
        let Some((vault, root)) = self.vault_here()? else {
            return Ok(Vec::new());
        };
        let Found {
            folders: disk,
            unread,
            ..
        } = find_floors(&root);
        let mut folders = recorded(&self.conn, &vault)?;
        folders.extend(disk.keys().chain(&unread).cloned());
        let mut out = Vec::new();
        for folder in folders {
            let records = floor_records(&self.conn, &vault, &folder)?;
            let there = on_disk(&root, &folder);
            let at = disk.get(&folder).map(Vec::as_slice).unwrap_or_default();
            let how = match read_key(at) {
                // What is under a place brain cannot read is not gone: it cannot be seen.
                _ if unread.iter().any(|u| within(&folder, u)) => Some(Drift::Unreadable),
                None if records.is_empty() => None,
                None if there.is_some() => Some(Drift::Removed),
                None => Some(Drift::Gone),
                Some(File { floor: None, .. }) => Some(Drift::Unreadable),
                Some(_) if records.is_empty() => Some(Drift::Unaccepted),
                Some(File {
                    floor: Some(file), ..
                }) => (records != [file]).then_some(Drift::Changed),
            };
            out.extend(how.map(|how| (there.unwrap_or(folder), how)));
        }
        Ok(out)
    }

    /// The floors in force, one per folder that has any: the stricter of an accepted record for
    /// the folder and its file; a file changed since a pass saw it, or no record names, is owner
    /// only, gone or not, and so is a place that cannot be read. Empty before a pass has named
    /// the vault.
    pub fn floors_in_force(&self) -> anyhow::Result<Vec<InForce>> {
        match self.vault_here()? {
            Some((id, root)) => in_force(&self.conn, &id, &root),
            None => Ok(Vec::new()),
        }
    }
}

impl Store {
    /// `floors_in_force` of every vault the store knows, each folder as the one path normaliser
    /// names it whole: what a floor on a vault folder holds back of the sessions held in it.
    pub fn vault_floors(&self) -> anyhow::Result<Vec<(String, Floor)>> {
        let mut st = self.conn.prepare("SELECT id, path FROM vaults")?;
        let vaults = st
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        let mut out = Vec::new();
        for (id, root) in vaults {
            let root = PathBuf::from(root);
            for f in in_force(&self.conn, &id, &root)? {
                let folder = normalise(&root.join(&f.folder))
                    .context("a floored folder has no normal form")?;
                out.push((folder, f.floor));
            }
        }
        Ok(out)
    }
}

/// What a walk would find now. A folder the last pass recorded, and which has not moved since,
/// is taken from that record: adding, removing or renaming anything in a folder moves its
/// times, and what a floor file says is read at every call either way. Any other folder is
/// walked again, with everything under it.
fn floors_now(conn: &Connection, vault: &str, root: &Path) -> anyhow::Result<Found> {
    let rows = last_walk(conn, vault)?;
    if rows.is_empty() {
        return Ok(find_floors(root));
    }
    let mut found = Found::default();
    // What is under a folder walked afresh begins with it, and sorts after it.
    let mut walked: Vec<String> = Vec::new();
    for (rel, (recorded, holds)) in rows {
        if walked.iter().any(|w| rel.starts_with(w)) {
            continue;
        }
        let dir = below(root, &rel);
        let unmoved = recorded.is_some_and(|r| changed(&dir).is_ok_and(|now| stamp(now) == r));
        if !unmoved {
            walk(&dir, &rel, &mut found);
            walked.push(if rel.is_empty() { rel } else { rel + "/" });
        } else if holds {
            found.folders.entry(key(&rel)).or_default().push(dir);
        }
    }
    Ok(found)
}

/// The floors in force in the vault `id` at `root`, read on `conn`, which has the store's tables
/// in reach.
fn in_force(conn: &Connection, id: &str, root: &Path) -> anyhow::Result<Vec<InForce>> {
    let Found {
        folders: disk,
        unread,
        ..
    } = floors_now(conn, id, root)?;
    let mut folders = recorded(conn, id)?;
    folders.extend(disk.keys().chain(&unread).cloned());
    let mut out = Vec::new();
    for folder in folders {
        let mut floor = floor_records(conn, id, &folder)?
            .iter()
            .fold(Floor::open(), |all, record| floor::strictest(&all, record));
        let now = read_key(disk.get(&folder).map(Vec::as_slice).unwrap_or_default());
        let seen = conn
            .query_row(
                "SELECT s.hash, s.tier, s.providers, s.people, s.id,
                        EXISTS (SELECT 1 FROM floor_paths p
                                JOIN floors_accepted a ON a.id = p.id
                                WHERE p.vault = s.vault AND p.folder = s.folder
                                  AND p.id = s.id)
                 FROM floor_seen s WHERE s.vault = ?1 AND s.folder = ?2",
                params![id, folder],
                |r| {
                    Ok((
                        r.get::<_, Vec<u8>>(0)?,
                        floor_of(r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?),
                        r.get::<_, bool>(5)?,
                    ))
                },
            )
            .optional()?;
        let judged = match (seen, now) {
            _ if unread.contains(&folder) => Floor::owner_only(),
            // Seen under an id accepted for this folder, and since unchanged or gone:
            // what the pass saw holds.
            (Some((hash, saw, true)), now) if now.as_ref().is_none_or(|f| f.hash == hash) => saw,
            // No file and no pass saw one: the record alone holds.
            (None, None) => Floor::open(),
            // Unseen, changed or unaccepted, a file gone since the pass included: the
            // index may still hold the notes it guarded.
            _ => Floor::owner_only(),
        };
        floor = floor::strictest(&floor, &judged);
        out.push(InForce { folder, floor });
    }
    Ok(out)
}
