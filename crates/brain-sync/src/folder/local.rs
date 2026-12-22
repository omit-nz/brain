//! What changed on disk since sync last wrote it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use brain_note::{Entry, Skip, Vault};
use brain_platform::fs::is_link;
use brain_seal::ActorKind;
use brain_wire::Id;

use super::names::{Shared, aside, composed, fold, in_vault, key, sha, shared};
use super::{Changed, Excluded, FolderError, Here, LeftOut, Why, excluded};
use crate::log::Local;
use crate::state::{FileRow, State};

/// What changed in `folder` since sync last wrote it: new, edited, moved and deleted files, and
/// which files it leaves out. Nothing is sent before a pull has written the log here: after a lost
/// `sync.db` every file would read as new. A first pass that one file holds back has written the
/// others. A folder left completely empty with two or more files
/// gone is away, as a disk that is not mounted leaves its mount point. A new or renamed file whose
/// name another note has in the log, but for its case, is first renamed to a numbered one: the log
/// names no two notes alike.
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
    let mut changes = Vec::new();
    let mut left_out = Vec::new();
    let mut seen = HashSet::new();
    let mut new = Vec::new();
    let walk: Vec<Entry> = Vault::open(&shared.at)?.walk().collect();
    for (entry, row) in rows_of(&files, walk) {
        seen.extend(row.map(|row| row.file));
        let rel = match entry {
            Entry::Note { rel, .. } => rel,
            Entry::Skipped { rel, why } => {
                let why = match why {
                    Skip::Link => Why::Excluded(Excluded::Link),
                    Skip::TooLarge(_) => Why::Excluded(Excluded::TooLarge),
                    _ => Why::Unreadable,
                };
                left_out.push(LeftOut { path: rel, why });
                continue;
            }
        };
        let path = key(&rel);
        let in_vault = in_vault(&shared, &path);
        let Ok(body) = fs::read(shared.at.join(&rel)) else {
            left_out.push(LeftOut {
                path: rel,
                why: Why::Unreadable,
            });
            continue;
        };
        // An unwritten row's file is never sent: the next apply settles it first.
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
            None => new.push((path, body, actor)),
        }
    }

    let unseen = files.iter().filter(|row| !seen.contains(&row.file));
    let texts: Vec<_> = new
        .iter()
        .map(|(path, body, _)| (path.clone(), sha(body)))
        .collect();
    let (missing, renamed) = renames(&shared, unseen, &texts);
    let (gone, unwritten): (Vec<_>, Vec<_>) = missing.into_iter().partition(|row| row.written);
    // A file a pass renamed, or found renamed, and died before recording: the next apply settles it.
    let pending: HashSet<_> = unwritten.into_iter().flat_map(texts_here).collect();
    new.retain(|(_, body, _)| !pending.contains(&sha(body)));

    if gone.len() > 1 && fs::read_dir(&shared.at)?.next().is_none() {
        return Err(FolderError::Away);
    }

    // The names the log has once this is sent. A copy not sent yet has none.
    let left: HashSet<Id> = gone.iter().map(|row| row.file).collect();
    let mut names: HashSet<String> = files
        .iter()
        .filter(|row| row.version > 0 && !left.contains(&row.file))
        .map(|row| fold(&row.path))
        .collect();
    let mut moved: HashMap<&str, &FileRow> = HashMap::new();
    for row in gone {
        if let Some(to) = renamed.get(&row.file) {
            moved.insert(to, row);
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
        let from = moved.get(path.as_str());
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
    // A name is given up in the log before it is taken.
    let takes = |c: &Local| (c.base.is_none(), c.moved);
    changes.sort_by(|a, b| (takes(a), &a.path).cmp(&(takes(b), &b.path)));
    let mut named = Vec::new();
    for mut change in changes {
        if takes(&change) != (false, false) && !names.insert(fold(&change.path)) {
            let promised = |path: &str| names.contains(&fold(path));
            let Ok(to) = aside(vault, &shared, &change.path, promised) else {
                left_out.push(LeftOut {
                    path: change.path.into(),
                    why: Why::Unreadable,
                });
                continue;
            };
            names.insert(fold(&to));
            if let (ActorKind::Agent, Some(body)) = (change.actor, &change.body) {
                state.record_agent_write(&key(&in_vault(&shared, &to)), sha(body))?;
            }
            change.path = to;
        }
        named.push(change);
    }
    Ok(Changed {
        changes: named,
        left_out,
    })
}

/// Each entry of a walk of the whole folder with the row its file has, none for a new file.
pub(super) fn rows_of<'a>(
    rows: impl IntoIterator<Item = &'a FileRow>,
    walk: Vec<Entry>,
) -> Vec<(Entry, Option<&'a FileRow>)> {
    let rows: BTreeMap<String, &FileRow> = rows
        .into_iter()
        .map(|row| (row.path.clone(), row))
        .collect();
    let mut spelled: HashMap<String, Vec<&FileRow>> = HashMap::new();
    for row in rows.values() {
        spelled.entry(composed(&row.path)).or_default().push(row);
    }
    let path = |entry: &Entry| match entry {
        Entry::Note { rel, .. } | Entry::Skipped { rel, .. } => key(rel),
    };
    let on_disk: HashSet<String> = walk.iter().map(path).collect();
    let mut taken = HashSet::new();
    walk.into_iter()
        .map(|entry| {
            let row = row_of(&rows, &spelled, &on_disk, &taken, &path(&entry));
            taken.extend(row.map(|row| row.file));
            (entry, row)
        })
        .collect()
}

/// The texts a file of `row` may hold here with no edit. A new file whose write a death or a
/// refusal stopped was never on this disk, so no file here is known to be it.
fn texts_here(row: &FileRow) -> HashSet<[u8; 32]> {
    let replaced = row.replaces_hash.filter(|_| !row.written);
    let held = (row.written || replaced.is_some()).then_some(row.body_hash);
    held.into_iter().chain(replaced).collect()
}

/// What the person renamed, the one rule for a pull and a send. `unseen` are the rows no file of
/// the disk has, and `new` the files no row has, each with its text. Returns the rows whose file is
/// missing, and where each of them that was renamed is now: a move only where one file of a text
/// went and one of it appeared. An empty text tells no file from another.
pub(super) fn renames<'a>(
    shared: &Shared,
    unseen: impl Iterator<Item = &'a FileRow>,
    new: &[(String, [u8; 32])],
) -> (Vec<&'a FileRow>, HashMap<Id, String>) {
    let folded: HashSet<String> = new.iter().map(|(path, _)| fold(path)).collect();
    let missing: Vec<&FileRow> = unseen
        .filter(|row| row.version > 0)
        .filter(|row| folded.contains(&fold(&row.path)) || is_gone(shared, &row.path))
        .collect();
    let mut went: HashMap<[u8; 32], u32> = HashMap::new();
    for text in missing.iter().flat_map(|row| texts_here(row)) {
        *went.entry(text).or_default() += 1;
    }
    let mut renamed = HashMap::new();
    for row in &missing {
        let texts = texts_here(row);
        let mut found = new
            .iter()
            .filter(|(_, text)| texts.contains(text) && *text != sha(b""));
        if let (Some((path, text)), None) = (found.next(), found.next())
            && went[text] == 1
        {
            renamed.insert(row.file, path.clone());
        }
    }
    (missing, renamed)
}

/// The row of the file spelled `path`. A disk may hand a name back in another Unicode form, so a
/// row of that form answers when the disk holds no file of its own spelling. A disk that keeps both
/// forms holds two files, and the second is a new one.
fn row_of<'a>(
    rows: &BTreeMap<String, &'a FileRow>,
    spelled: &HashMap<String, Vec<&'a FileRow>>,
    on_disk: &HashSet<String>,
    taken: &HashSet<Id>,
    path: &str,
) -> Option<&'a FileRow> {
    rows.get(path).copied().or_else(|| {
        spelled
            .get(&composed(path))?
            .iter()
            .copied()
            .find(|row| !on_disk.contains(&row.path) && !taken.contains(&row.file))
    })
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

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashMap, HashSet};

    use brain_wire::Id;

    use super::{composed, row_of};
    use crate::state::{FileRow, Origin};

    #[test]
    fn a_second_file_of_another_unicode_form_is_a_new_one() {
        let (held, other) = ("caf\u{e9}.md", "cafe\u{301}.md");
        let row = FileRow {
            log: Id([2; 16]),
            file: Id([1; 16]),
            path: held.into(),
            version: 1,
            body_hash: [0; 32],
            replaces_hash: None,
            body: None,
            origin: Origin::Received,
            written: true,
        };
        let rows = BTreeMap::from([(held.to_string(), &row)]);
        let spelled = HashMap::from([(composed(held), vec![rows[held]])]);
        let none = HashSet::new();
        let both = HashSet::from([held.to_string(), other.to_string()]);
        let only = HashSet::from([other.to_string()]);
        assert!(row_of(&rows, &spelled, &both, &none, other).is_none());
        assert!(row_of(&rows, &spelled, &both, &none, held).is_some());
        assert!(row_of(&rows, &spelled, &only, &none, other).is_some());
    }
}
