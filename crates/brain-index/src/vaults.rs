//! A vault's folder, its mark and the store's row for it.

use std::cell::OnceCell;
use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::Path;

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
    // V1.
    if let Some(row) = rows.iter().find(|r| r.path == root) {
        return Recognised::Known(row.id.clone());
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

/// The identity of the folder at `path` as the store holds it.
fn identity(path: &Path) -> Option<String> {
    dir_id(path).ok().flatten().map(|id| id.to_string())
}

/// `recognise` over the store's rows and the disk. `store` is the schema the store is under in
/// `conn`.
pub(crate) fn look(conn: &Connection, store: &str, root: &Path) -> anyhow::Result<Recognised> {
    // A known path needs nothing of the disk, and a recorded folder on a slow mount none of it.
    let known = conn
        .query_row(
            &format!("SELECT id FROM {store}.vaults WHERE path = ?1"),
            [root.to_string_lossy()],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(id) = known {
        return Ok(Recognised::Known(id));
    }
    let mut st = conn.prepare(&format!("SELECT id, path, fs_identity FROM {store}.vaults"))?;
    let rows = st
        .query_map([], |r| {
            let path: String = r.get(1)?;
            let at = Path::new(&path);
            Ok(Row {
                id: r.get(0)?,
                identity: r.get(2)?,
                path_is_dir: !matches!(
                    fs::metadata(at),
                    Err(e) if e.kind() == io::ErrorKind::NotFound
                ),
                path_identity: identity(at),
                path,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let found = OnceCell::new();
    let mark = mark::read(root).ok().flatten();
    Ok(recognise(
        &root.to_string_lossy(),
        identity(root).as_deref(),
        mark.as_ref(),
        &rows,
        &|vault| {
            let here = found.get_or_init(|| hashes(root));
            overlap(conn, store, vault, here).unwrap_or(0.0)
        },
    ))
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

/// What a pass says when it cannot tell whether the folder at `root` is a vault brain knows.
pub(crate) fn question(
    conn: &Connection,
    store: &str,
    root: &Path,
    doubt: &Doubt,
) -> anyhow::Result<String> {
    let here = root.display();
    Ok(match doubt {
        Doubt::TwoFolders { recorded } => format!(
            "brain cannot tell which folder is your vault, {recorded} or {here}; run `brain init` \
             in the one you mean"
        ),
        Doubt::Overlap { vault, .. } => {
            let percent = (overlap(conn, store, vault, &hashes(root))? * 100.0) as u32;
            format!(
                "{here} looks like your vault moved, holding {percent}% of its notes; run `brain \
                 init` there to say so"
            )
        }
    })
}

/// Points the vault `vault` at `root`, keeping where it was. `reread` makes the next pass read
/// every file once, for files that may be others than the ones recorded.
pub(crate) fn rebind(
    conn: &Connection,
    store: &str,
    vault: &str,
    root: &Path,
    identity: Option<&str>,
    reread: bool,
) -> anyhow::Result<()> {
    let root = root.to_string_lossy();
    let old: String = conn.query_row(
        &format!("SELECT path FROM {store}.vaults WHERE id = ?1"),
        [vault],
        |r| r.get(0),
    )?;
    conn.execute(
        &format!("UPDATE {store}.vaults SET path = ?2, fs_identity = ?3 WHERE id = ?1"),
        params![vault, root, identity],
    )?;
    conn.execute(
        &format!("UPDATE {store}.sources SET path = ?2 WHERE vault = ?1 AND kind = 'home'"),
        params![vault, root],
    )?;
    let key = format!("vault.{vault}.was");
    let held: Option<String> = conn
        .query_row(
            &format!("SELECT value FROM {store}.meta WHERE key = ?1"),
            [&key],
            |r| r.get(0),
        )
        .optional()?;
    let mut was: Vec<String> = held
        .map(|held| serde_json::from_str(&held))
        .transpose()?
        .unwrap_or_default();
    if old != root && !was.contains(&old) {
        was.push(old);
    }
    conn.execute(
        &format!(
            "INSERT INTO {store}.meta(key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value"
        ),
        params![key, serde_json::to_string(&was)?],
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
/// folder recorded.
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
    let now = identity(root);
    let reread = now.is_none() || now != recorded;
    rebind(conn, store, vault, root, now.as_deref(), reread)
}

/// Keeps the identity of the folder at `root` as the vault's: the folder at a recorded path may be
/// another by now, or have had its birth time lowered.
pub(crate) fn refresh(
    conn: &Connection,
    store: &str,
    vault: &str,
    root: &Path,
) -> anyhow::Result<()> {
    conn.execute(
        &format!(
            "UPDATE {store}.vaults SET fs_identity = ?2 WHERE id = ?1 AND fs_identity IS NOT ?2"
        ),
        params![vault, identity(root)],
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

    #[test]
    fn a_folder_that_cannot_be_read_keeps_its_identity() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE vaults(id TEXT, fs_identity TEXT);
             INSERT INTO vaults VALUES ('v', 'held');",
        )
        .unwrap();
        let gone = tempfile::tempdir().unwrap().path().join("gone");
        refresh(&conn, "main", "v", &gone).unwrap();
        let held: Option<String> = conn
            .query_row("SELECT fs_identity FROM vaults", [], |r| r.get(0))
            .unwrap();
        assert_eq!(held.as_deref(), Some("held"));
    }
}
