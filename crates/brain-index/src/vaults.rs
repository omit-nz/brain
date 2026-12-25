//! A vault's folder, its mark and the store's row for it.

use brain_platform::fs::is_folder;
use std::cell::OnceCell;
use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::Path;

use anyhow::Context;
use brain_note::mark::{self, Mark};
use brain_note::{Entry, Note, Vault};
use brain_platform::fs::dir_id;
use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

/// A vault row of the store, and what is on disk at its path now.
#[derive(Debug, Clone)]
pub struct Row {
    pub id: String,
    pub path: String,
    pub identity: Option<String>,
    /// False only when there is nothing at the path: a folder that cannot be read may be there.
    pub path_is_dir: bool,
    pub path_identity: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Recognised {
    /// The row at this path.
    Known(String),
    /// The row of this id, moved here.
    Rebind(String),
    /// No row: the vault of `id`, when its mark names one brain has no record of.
    New { id: Option<Uuid> },
    /// Only the person can say.
    Ask(Doubt),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Doubt {
    /// This folder and the recorded one both carry the vault's mark.
    TwoFolders { recorded: String },
    /// The recorded folder is gone and this one, with no mark, holds many of its notes.
    Overlap { vault: String, path: String },
}

/// Which of the vaults in `rows` the folder at `root` is: the first rule that matches, over every
/// row. `overlap` is the share of a vault's recorded notes the folder holds, asked only when
/// nothing else says.
pub fn recognise(
    root: &str,
    root_identity: Option<&str>,
    mark: Option<&Mark>,
    rows: &[Row],
    overlap: &dyn Fn(&str) -> f64,
) -> Recognised {
    // V0 and V1.
    if let Some(found) = named(root, root_identity, rows) {
        return found;
    }
    let Some(mark) = mark else {
        // V7 and V8.
        return rows
            .iter()
            .find(|r| !r.path_is_dir && overlap(&r.id) >= 0.5)
            .map_or(Recognised::New { id: None }, |r| {
                Recognised::Ask(Doubt::Overlap {
                    vault: r.id.clone(),
                    path: r.path.clone(),
                })
            });
    };
    // V6.
    let Some(row) = rows.iter().find(|r| Uuid::parse_str(&r.id) == Ok(mark.id)) else {
        return Recognised::New { id: Some(mark.id) };
    };
    let recorded = row.identity.as_deref();
    let here = recorded.is_some() && root_identity == recorded;
    // V2 and V3.
    if !row.path_is_dir || here {
        return Recognised::Rebind(row.id.clone());
    }
    // V4.
    if recorded.is_some() && root_identity.is_some() && row.path_identity.as_deref() == recorded {
        return Recognised::New { id: None };
    }
    // V5.
    Recognised::Ask(Doubt::TwoFolders {
        recorded: row.path.clone(),
    })
}

/// The vault the folder at `root` is by what the rows alone say: the row that records this very
/// folder, whatever holds its path, failing that the row at this path. Among rows that record the
/// folder, the one at this path wins.
fn named(root: &str, root_identity: Option<&str>, rows: &[Row]) -> Option<Recognised> {
    let records = root_identity.and_then(|here| {
        rows.iter()
            .filter(|r| r.identity.as_deref() == Some(here))
            .min_by_key(|r| r.path != root)
    });
    let row = records.or_else(|| rows.iter().find(|r| r.path == root))?;
    Some(match row.path == root {
        true => Recognised::Known(row.id.clone()),
        false => Recognised::Rebind(row.id.clone()),
    })
}

/// The identity of the folder at `path` as the store holds it.
fn identity(path: &Path) -> Option<String> {
    dir_id(path).ok().flatten().map(|id| id.to_string())
}

/// `recognise` over the store's rows and the disk. `store` is the schema the store is under in
/// `conn`.
pub(crate) fn look(conn: &Connection, store: &str, root: &Path) -> anyhow::Result<Recognised> {
    look_sharing(conn, store, root, &OnceCell::new())
}

/// The folder's notes as `look` reads them, kept so a second look in the same pass does not read
/// them again.
pub(crate) type Read = OnceCell<HashSet<Vec<u8>>>;

/// `look`, reading the folder's notes into `read` at most once, or taking them from it when an
/// earlier look of this pass read them.
pub(crate) fn look_sharing(
    conn: &Connection,
    store: &str,
    root: &Path,
    read: &Read,
) -> anyhow::Result<Recognised> {
    let at = root.to_string_lossy();
    let here = identity(root);
    let mut rows = rows(conn, store)?;
    // A folder the rows name needs nothing of the others on disk, one on a slow mount included.
    if let Some(found) = named(&at, here.as_deref(), &rows) {
        return Ok(found);
    }
    for row in &mut rows {
        let there = Path::new(&row.path);
        row.path_is_dir = !matches!(
            fs::metadata(there),
            Err(e) if e.kind() == io::ErrorKind::NotFound
        );
        row.path_identity = identity(there);
    }
    let mark = mark::read(root).ok().flatten();
    let recognised = recognise(&at, here.as_deref(), mark.as_ref(), &rows, &|vault| {
        let here = read.get_or_init(|| {
            // Held here, a test runs other writers while a pass reads the folder.
            brain_platform::fs::wait_at_gate("BRAIN_TEST_OVERLAP_GATE");
            hashes(root)
        });
        overlap(conn, store, vault, here).unwrap_or(0.0)
    });
    Ok(match recognised {
        // A vault whose path another took is asked about by the last place it was.
        Recognised::Ask(Doubt::Overlap { vault, path }) if path.is_empty() => {
            let path = was(conn, store, &vault)?.pop().unwrap_or_default();
            Recognised::Ask(Doubt::Overlap { vault, path })
        }
        other => other,
    })
}

/// What `look` asks of a person about the folder at `root`, looked at with no write held, so another
/// writer is not kept waiting while the folder is read. `None` when it asks nothing, and when the
/// store's vault rows changed while it looked, as they do when the person answers meanwhile: the
/// caller then looks again under the write.
pub(crate) fn doubt_unheld(
    conn: &Connection,
    store: &str,
    root: &Path,
    read: &Read,
) -> anyhow::Result<Option<Doubt>> {
    let before = recorded(conn, store)?;
    let Recognised::Ask(doubt) = look_sharing(conn, store, root, read)? else {
        return Ok(None);
    };
    Ok((recorded(conn, store)? == before).then_some(doubt))
}

/// The store's vault rows as recorded: id, path and folder identity.
fn recorded(
    conn: &Connection,
    store: &str,
) -> anyhow::Result<Vec<(String, String, Option<String>)>> {
    let mut rows: Vec<_> = rows(conn, store)?
        .into_iter()
        .map(|r| (r.id, r.path, r.identity))
        .collect();
    rows.sort();
    Ok(rows)
}

/// The vault the folder at `root` is by its identity or its path, when either names one.
pub(crate) fn by_folder(
    conn: &Connection,
    store: &str,
    root: &Path,
) -> anyhow::Result<Option<String>> {
    let rows = rows(conn, store)?;
    let found = named(&root.to_string_lossy(), identity(root).as_deref(), &rows);
    Ok(match found {
        Some(Recognised::Known(id) | Recognised::Rebind(id)) => Some(id),
        _ => None,
    })
}

/// The store's vault rows, with nothing read of the disk.
fn rows(conn: &Connection, store: &str) -> anyhow::Result<Vec<Row>> {
    let mut st = conn.prepare(&format!("SELECT id, path, fs_identity FROM {store}.vaults"))?;
    let rows = st
        .query_map([], |r| {
            Ok(Row {
                id: r.get(0)?,
                path: r.get(1)?,
                identity: r.get(2)?,
                path_is_dir: false,
                path_identity: None,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Every place the vault `vault` was before where it is, oldest first.
pub(crate) fn was(conn: &Connection, store: &str, vault: &str) -> anyhow::Result<Vec<String>> {
    let held: Option<String> = conn
        .query_row(
            &format!("SELECT value FROM {store}.meta WHERE key = ?1"),
            [format!("vault.{vault}.was")],
            |r| r.get(0),
        )
        .optional()?;
    Ok(held
        .map(|held| serde_json::from_str(&held))
        .transpose()?
        .unwrap_or_default())
}

/// The key naming the vault that left `path` last.
pub(crate) fn left_key(path: &str) -> String {
    format!("left.{path}")
}

/// Records that the vault `vault` is no longer at `path`.
fn leave(conn: &Connection, store: &str, vault: &str, path: &str) -> anyhow::Result<()> {
    if path.is_empty() {
        return Ok(());
    }
    let mut held = was(conn, store, vault)?;
    held.retain(|p| p != path);
    held.push(path.to_string());
    let set = format!(
        "INSERT INTO {store}.meta(key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value"
    );
    let places = serde_json::to_string(&held)?;
    conn.execute(&set, [format!("vault.{vault}.was"), places])?;
    conn.execute(&set, [&left_key(path), vault])?;
    Ok(())
}

/// Writes where the vault `vault` is: its row and its home source.
fn place(conn: &Connection, store: &str, vault: &str, path: &str) -> anyhow::Result<()> {
    conn.execute(
        &format!("UPDATE {store}.vaults SET path = ?2 WHERE id = ?1"),
        [vault, path],
    )?;
    conn.execute(
        &format!("UPDATE {store}.sources SET path = ?2 WHERE vault = ?1 AND kind = 'home'"),
        [vault, path],
    )?;
    Ok(())
}

/// The hash of every note the folder at `root` holds.
fn hashes(root: &Path) -> HashSet<Vec<u8>> {
    let Ok(vault) = Vault::open(root) else {
        return HashSet::new();
    };
    vault
        .walk()
        .filter_map(|entry| match entry {
            Entry::Note { rel, place } => {
                let raw = vault.read(&rel).ok()?;
                Some(Note::parse(&rel, &raw, place).hash.to_vec())
            }
            Entry::Skipped { .. } => None,
        })
        .collect()
}

/// The share of the notes recorded in the vault `vault` whose bytes are among `here`.
fn overlap(
    conn: &Connection,
    store: &str,
    vault: &str,
    here: &HashSet<Vec<u8>>,
) -> anyhow::Result<f64> {
    let mut st = conn.prepare(&format!(
        "SELECT n.file_hash FROM {store}.notes n JOIN {store}.sources s ON s.id = n.source
         WHERE s.vault = ?1 AND n.here = 1"
    ))?;
    let recorded = st
        .query_map([vault], |r| r.get::<_, Vec<u8>>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let held = recorded.iter().filter(|h| here.contains(*h)).count();
    Ok(held as f64 / recorded.len().max(1) as f64)
}

/// What a pass fails with when it cannot tell whether the folder at `root` is a vault brain
/// knows: the question only a person can answer.
#[derive(Debug)]
pub struct Doubted(pub String);

impl std::fmt::Display for Doubted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Doubted {}

/// What a pass says when it cannot tell whether the folder at `root` is a vault brain knows.
pub(crate) fn question(root: &Path, doubt: &Doubt) -> String {
    let here = root.display();
    match doubt {
        Doubt::TwoFolders { recorded } => format!(
            "brain cannot tell which folder is your vault, {recorded} or {here}, so it has left \
             both as they were"
        ),
        Doubt::Overlap { .. } => format!(
            "{here} looks like your vault moved, holding at least half of its notes, so brain has \
             left everything as it was"
        ),
    }
}

/// Points the vault `vault` at `root`, keeping where it was. One vault is at one path: another
/// recorded at `root` is left with none. `reread` makes the next pass read every file once, for
/// files that may be others than the ones recorded.
pub(crate) fn rebind(
    conn: &Connection,
    store: &str,
    vault: &str,
    root: &Path,
    identity: Option<&str>,
    reread: bool,
) -> anyhow::Result<()> {
    let root = root.to_string_lossy();
    for other in rows(conn, store)? {
        if other.path == root && other.id != vault {
            leave(conn, store, &other.id, &root)?;
            place(conn, store, &other.id, "")?;
        }
    }
    let old: String = conn.query_row(
        &format!("SELECT path FROM {store}.vaults WHERE id = ?1"),
        [vault],
        |r| r.get(0),
    )?;
    if old != root {
        leave(conn, store, vault, &old)?;
    }
    place(conn, store, vault, &root)?;
    conn.execute(
        &format!("UPDATE {store}.vaults SET fs_identity = ?2 WHERE id = ?1"),
        params![vault, identity],
    )?;
    if reread {
        conn.execute(
            &format!(
                "UPDATE {store}.notes SET mtime_ns = -1 WHERE here = 1
                 AND source IN (SELECT id FROM {store}.sources WHERE vault = ?1)"
            ),
            [vault],
        )?;
    }
    Ok(())
}

/// `rebind` to the folder at `root` as it is now: its files are read again unless it is the very
/// folder recorded. A folder that is not there changes nothing.
pub(crate) fn move_to(
    conn: &Connection,
    store: &str,
    vault: &str,
    root: &Path,
) -> anyhow::Result<()> {
    let recorded: Option<String> = conn.query_row(
        &format!("SELECT fs_identity FROM {store}.vaults WHERE id = ?1"),
        [vault],
        |r| r.get(0),
    )?;
    let gone = || format!("the folder {} is not there", root.display());
    anyhow::ensure!(is_folder(root), gone());
    let now = dir_id(root).with_context(gone)?.map(|id| id.to_string());
    let reread = now.is_none() || now != recorded;
    rebind(conn, store, vault, root, now.as_deref(), reread)
}

/// Keeps the identity of the folder at `root` as the vault's: the folder at a recorded path may be
/// another by now, or have had its birth time lowered. What cannot be read now, a link or nothing
/// at the path included, keeps what is held.
pub(crate) fn refresh(
    conn: &Connection,
    store: &str,
    vault: &str,
    root: &Path,
) -> anyhow::Result<()> {
    if !is_folder(root) {
        return Ok(());
    }
    let Ok(now) = dir_id(root) else {
        return Ok(());
    };
    conn.execute(
        &format!(
            "UPDATE {store}.vaults SET fs_identity = ?2 WHERE id = ?1 AND fs_identity IS NOT ?2"
        ),
        params![vault, now.map(|id| id.to_string())],
    )?;
    Ok(())
}

/// What is wrong with the mark of the vault `id` at `root`: nothing when it names `id`, or is not
/// there.
pub(crate) fn mark_problem(root: &Path, id: &str) -> Option<String> {
    let at = root.display();
    match mark::read(root) {
        Ok(None) => None,
        Ok(Some(Mark { id: named, .. })) if Uuid::parse_str(id) == Ok(named) => None,
        Ok(Some(m)) => Some(format!(
            ".brain in {at} names another vault ({}); brain keeps its own record here and leaves \
             it as it is",
            m.id
        )),
        Err(e) => Some(unreadable(root, &e)),
    }
}

/// The sentence for a mark that cannot be read.
pub(crate) fn unreadable(root: &Path, why: &mark::MarkError) -> String {
    format!(
        "brain cannot read .brain in {}: {why}; fix it or take it out, and brain will go on",
        root.display()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{self, Durability};

    #[test]
    fn a_folder_that_cannot_be_read_keeps_its_identity() {
        let data = tempfile::tempdir().unwrap();
        const TABLE: &str = "CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT);
             CREATE TABLE vaults(id TEXT, fs_identity TEXT);
             INSERT INTO vaults VALUES ('v', 'held');";
        let migrations = db::Migrations {
            namespace: "t",
            steps: &[("0001_t", TABLE)],
        };
        let conn = db::open(&data.path().join("t.db"), &migrations, Durability::Normal).unwrap();
        let gone = tempfile::tempdir().unwrap().path().join("gone");
        refresh(&conn, "main", "v", &gone).unwrap();
        let held: Option<String> = conn
            .query_row("SELECT fs_identity FROM vaults", [], |r| r.get(0))
            .unwrap();
        assert_eq!(held.as_deref(), Some("held"));
    }
}
