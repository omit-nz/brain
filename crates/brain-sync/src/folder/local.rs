//! What changed on disk since sync last wrote it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use brain_note::{Entry, Skip, Vault};
use brain_platform::fs::is_link;
use brain_seal::ActorKind;
use brain_wire::Id;

use super::names::{Shared, composed, fold, in_vault, key, sha, shared};
use super::{Changed, Excluded, FolderError, Here, LeftOut, Why, excluded};
use crate::log::Local;
use crate::state::{FileRow, State};

/// What changed in `folder` since sync last wrote it: new, edited, moved and deleted files, and
/// which files it leaves out. Nothing is sent before a pull has written the log here: after a lost
/// `sync.db` every file would read as new. A first pass that one file holds back has written the
/// others. A folder left completely empty with two or more files
/// gone is away, as a disk that is not mounted leaves its mount point.
pub fn local_changes(
    state: &State,
    vault: &Vault,
    folder: &Path,
    here: &Here,
) -> Result<Changed, FolderError> {
    let shared = shared(vault, folder)?;
    let log = log_of(state, &shared)?;
    let files = state.files(log)?;
    if state.cursor(log)? == 0 && !files.iter().any(|row| row.written) {
        return Ok(Changed {
            changes: Vec::new(),
            left_out: Vec::new(),
        });
    }
    let rows: BTreeMap<String, FileRow> = files
        .into_iter()
        .map(|row| (composed(&row.path), row))
        .collect();

    let mut changes = Vec::new();
    let mut left_out = Vec::new();
    let mut seen = HashSet::new();
    let mut new = Vec::new();
    for entry in Vault::open(&shared.at)?.walk() {
        let rel = match entry {
            Entry::Note { rel, .. } => rel,
            Entry::Skipped { rel, why } => {
                let why = match why {
                    Skip::Link => Why::Excluded(Excluded::Link),
                    Skip::TooLarge(_) => Why::Excluded(Excluded::TooLarge),
                    _ => Why::Unreadable,
                };
                seen.insert(composed(&key(&rel)));
                left_out.push(LeftOut { path: rel, why });
                continue;
            }
        };
        let path = key(&rel);
        let in_vault = in_vault(&shared, &path);
        let Ok(body) = fs::read(shared.at.join(&rel)) else {
            seen.insert(composed(&path));
            left_out.push(LeftOut {
                path: rel,
                why: Why::Unreadable,
            });
            continue;
        };
        seen.insert(composed(&path));
        // An unwritten row's file is never sent: the next apply settles it first.
        let row = rows.get(&composed(&path));
        if row.is_some_and(|row| !row.written && row.version > 0) {
            continue;
        }
        if let Some(why) = excluded(vault, &here.save, &in_vault, &body) {
            left_out.push(LeftOut {
                path: rel,
                why: Why::Excluded(why),
            });
            continue;
        }
        let actor = if state.is_agent_write(&key(&in_vault), sha(&body))? {
            ActorKind::Agent
        } else {
            ActorKind::Unrecorded
        };
        match row {
            // A conflict copy: no entry of the log holds it yet.
            Some(row) if row.version == 0 => changes.push(Local {
                file: row.file,
                base: None,
                path,
                body: Some(body),
                moved: false,
                actor,
            }),
            Some(row) if row.body_hash != sha(&body) => changes.push(Local {
                file: row.file,
                base: Some(row.version),
                path,
                body: Some(body),
                moved: false,
                actor,
            }),
            Some(_) => {}
            None if moved_under_a_pass(&shared, &rows, &body) => {}
            None => new.push((path, body, actor)),
        }
    }

    let folded: HashSet<String> = new.iter().map(|(path, ..)| fold(path)).collect();
    let gone: Vec<&FileRow> = rows
        .values()
        .filter(|row| row.written && row.version > 0 && !seen.contains(&composed(&row.path)))
        .filter(|row| folded.contains(&fold(&row.path)) || is_gone(&shared, &row.path))
        .collect();

    if gone.len() > 1 && fs::read_dir(&shared.at)?.next().is_none() {
        return Err(FolderError::Away);
    }

    // A move only where one file of a body went and one of it appeared.
    let mut went: HashMap<[u8; 32], u32> = HashMap::new();
    for row in &gone {
        *went.entry(row.body_hash).or_default() += 1;
    }
    let mut came: HashMap<[u8; 32], u32> = HashMap::new();
    for (_, body, _) in &new {
        *came.entry(sha(body)).or_default() += 1;
    }
    let mut moved: HashMap<[u8; 32], &FileRow> = HashMap::new();
    for row in gone {
        if went[&row.body_hash] == 1 && came.get(&row.body_hash) == Some(&1) {
            moved.insert(row.body_hash, row);
        } else {
            // A removed or archived note leaves no copy of its text behind.
            state.clear_merge_base(log, row.file)?;
            changes.push(Local {
                file: row.file,
                base: Some(row.version),
                path: row.path.clone(),
                body: None,
                moved: false,
                actor: ActorKind::Unrecorded,
            });
        }
    }
    for (path, body, actor) in new {
        let from = moved.get(&sha(&body));
        changes.push(Local {
            file: match from {
                Some(row) => row.file,
                None => new_id()?,
            },
            base: from.map(|row| row.version),
            moved: from.is_some(),
            path,
            // A move says only where the file went: with a body it would be sent as a new put.
            body: from.is_none().then_some(body),
            actor,
        });
    }
    changes.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(Changed { changes, left_out })
}

/// Whether `body` is a file a pass renamed and died before recording: its row is unwritten and
/// nothing is at its path. The next apply settles it.
fn moved_under_a_pass(shared: &Shared, rows: &BTreeMap<String, FileRow>, body: &[u8]) -> bool {
    let held = sha(body);
    rows.values()
        .any(|r| !r.written && r.version > 0 && r.body_hash == held && is_gone(shared, &r.path))
}

fn log_of(state: &State, shared: &Shared) -> Result<Id, FolderError> {
    let found = state
        .folders()?
        .into_iter()
        .find(|(_, path)| path.canonicalize().is_ok_and(|p| p == shared.at));
    Ok(found
        .map(|(log, _)| log)
        .ok_or_else(|| anyhow::anyhow!("the folder is no shared folder"))?)
}

/// Only a file that is certainly not there is a delete: one that cannot be looked at, or that
/// sits behind a link, is still the person's.
fn is_gone(shared: &Shared, path: &str) -> bool {
    let mut at = shared.at.clone();
    for part in path.split('/') {
        at.push(part);
        if is_link(&at) {
            return false;
        }
    }
    fs::symlink_metadata(&at).is_err_and(|e| e.kind() == ErrorKind::NotFound)
}

pub(super) fn new_id() -> Result<Id, FolderError> {
    let mut id = [0; 16];
    getrandom::fill(&mut id).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
    Ok(Id(id))
}
