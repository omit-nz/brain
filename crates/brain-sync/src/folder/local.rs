//! What changed on disk since sync last wrote it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use brain_note::norm::fold;
use brain_note::{Entry, Skip, Vault};
use brain_platform::fs::is_link;
use brain_seal::ActorKind;
use brain_wire::Id;

use super::exclude::filtered;
use super::names::{Shared, aside, composed, in_vault, key, sha, shared};
use super::{Changed, Excluded, FolderError, Here, Judge, Judged, LeftOut, Why, excluded};
use crate::log::Local;
use crate::state::{FileRow, State};

/// What changed in `folder` since sync last wrote it: new, edited, moved and deleted files, and
/// which files it leaves out. Nothing is sent before a pull has written the log here: after a lost
/// `sync.db` every file would read as new. A first pass that one file holds back has written the
/// others. A folder that was `emptied` is away. A file behind the log, whose newer text was left out
/// here, sends its rename and nothing more of itself: an edit goes as a new file under a number, and
/// a delete is not sent. One that is gone from here keeps its row, and so its name, until the log
/// says more of it. A new or renamed file whose
/// name another note has in the log, but for its case, is first renamed to a numbered one: the log
/// names no two notes alike. A text is sent only where `judge` clears it, by its path and the hash
/// of the bytes to be sent: one that is held is left out, and so is the rename of a file that is,
/// which is no delete. What it cleared is in `Changed::asked`, to be asked again before a commit.
pub fn local_changes(
    state: &State,
    vault: &Vault,
    folder: &Path,
    log: Id,
    here: &Here,
    judge: Judge<'_>,
) -> Result<Changed, FolderError> {
    let shared = shared(vault, folder)?;
    mapped(state, log, vault, &shared)?;
    let files = state.files(log)?;
    if state.cursor(log)? == 0 && !files.iter().any(|row| row.written) {
        return Ok(Changed {
            changes: Vec::new(),
            left_out: Vec::new(),
            asked: HashMap::new(),
        });
    }
    // A file whose newer version could not be written yet is not sent over it.
    let waiting = state.waiting(log)?;
    let waits: HashSet<Id> = waiting.iter().map(|(file, _)| *file).collect();
    let mut changes = Vec::new();
    let mut left_out = Vec::new();
    let mut seen = HashSet::new();
    let mut new = Vec::new();
    let mut asked = HashMap::new();
    // Each new file that is the edit of a note behind the log, with the row that note has.
    let mut edits_behind = HashMap::new();
    let walk: Vec<Entry> = Vault::open(&shared.at)?.walk().collect();
    for (entry, row) in rows_of(&shared, &files, walk) {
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
        if row.is_some_and(|row| waits.contains(&row.file) || (!row.written && row.version > 0)) {
            continue;
        }
        if let Some(why) = excluded(vault, &here.save, &in_vault, &body) {
            left_out.push(LeftOut {
                path: rel,
                why: Why::Excluded(why),
            });
            continue;
        }
        // One that says what the log has sends nothing, whatever the index says of it.
        let text = sha(&body);
        let sends = row.is_none_or(|row| row.version == 0 || row.body_hash != text);
        let held = match sends {
            true if filtered(&body) => Some(Why::Held),
            true => held(judge(&in_vault, text)),
            false => None,
        };
        if let (Some(why), Some(_)) = (held, row) {
            left_out.push(LeftOut { path: rel, why });
            continue;
        }
        let actor = if state.is_agent_write(&key(&in_vault), sha(&body))? {
            ActorKind::Agent
        } else {
            ActorKind::Unrecorded
        };
        let before = changes.len();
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
            // The log has a newer text of it that was left out here, so this one is not put over
            // it: it goes as a new file, under a number as the log still has the name.
            Some(row) if row.behind && row.body_hash != sha(&body) => {
                let file = new_id()?;
                edits_behind.insert(file, row.file);
                changes.push(Local {
                    file,
                    base: None,
                    path,
                    body: Some(body),
                    moved: false,
                    actor,
                });
            }
            Some(row) if row.body_hash != sha(&body) => changes.push(Local {
                file: row.file,
                base: Some(row.version),
                // As the log spells it: a disk that ignores case may spell the folders otherwise.
                path: row.path.clone(),
                body: Some(body),
                moved: false,
                actor,
            }),
            // Put back with the text it had: its row stands for a file again.
            Some(row) if row.kept_for_its_name() => state.keep_merge_base(log, row.file, &body)?,
            Some(_) => {}
            None => new.push((path, body, actor, held)),
        }
        // A file with a row gives a change only for a text the judge cleared just above.
        if let Some(change) = changes.get(before) {
            asked.insert(change.file, (in_vault, text));
        }
    }

    let unseen = files.iter().filter(|row| !seen.contains(&row.file));
    let texts: Vec<_> = new
        .iter()
        .map(|(path, body, ..)| (path.clone(), sha(body)))
        .collect();
    let (missing, renamed) = renames(&shared, unseen, &texts);
    let (mut gone, unwritten): (Vec<_>, Vec<_>) = missing
        .into_iter()
        .partition(|row| row.written && !waits.contains(&row.file));
    // A file a pass renamed, or found renamed, and died before recording: the next apply settles it.
    let pending: HashSet<_> = unwritten.into_iter().flat_map(texts_here).collect();
    new.retain(|(_, body, ..)| !pending.contains(&sha(body)));

    if emptied(&shared, &files)? {
        return Err(FolderError::Away);
    }

    let mut stay = HashSet::new();
    for (path, .., held) in &new {
        if let Some(why) = *held {
            stay.insert(path.clone());
            left_out.push(LeftOut {
                path: path.into(),
                why,
            });
        }
    }
    new.retain(|(path, ..)| !stay.contains(path));
    gone.retain(|row| renamed.get(&row.file).is_none_or(|to| !stay.contains(to)));
    // A note behind the log and gone from here says nothing of the newer text: its row stays, and
    // with it the name the log has for it, until the log says more of the note.
    let (behind, gone): (Vec<_>, Vec<_>) = gone
        .into_iter()
        .partition(|row| row.behind && !renamed.contains_key(&row.file));
    for row in behind {
        // A removed note leaves no copy of its text behind.
        state.clear_merge_base(log, row.file)?;
    }

    // The names the log has once this is sent. A copy not sent yet has none.
    let left: HashSet<Id> = gone.iter().map(|row| row.file).collect();
    let mut names: HashSet<String> = files
        .iter()
        .filter(|row| row.version > 0 && !left.contains(&row.file))
        .map(|row| fold(&row.path))
        .chain(waiting.iter().map(|(_, word)| fold(&word.path)))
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
    for (path, body, actor, _) in new {
        let from = moved.get(path.as_str());
        let file = match from {
            Some(row) => row.file,
            None => new_id()?,
        };
        asked.insert(file, (in_vault(&shared, &path), sha(&body)));
        changes.push(Local {
            file,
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
            // Its row goes only now that its file has another name: until then the row is what
            // keeps this text from going out over the newer one.
            if let Some(&of) = edits_behind.get(&change.file) {
                state.forget_file(log, of)?;
            }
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
        asked,
    })
}

/// What a system puts in a folder of its own accord, as `emptied` reads names, besides those that
/// start with a dot.
const SYSTEM_NAMES: [&str; 3] = ["desktop.ini", "thumbs.db", "icon\r"];

/// Whether the folder was emptied of its notes, as a disk that is not mounted leaves its mount
/// point: it had more than one, and holds nothing a person put there. With anything else still in
/// it, what is gone was deleted. Where every note is behind the log no delete would be sent, so a
/// teammate's next note is taken.
pub(super) fn emptied<'a>(
    shared: &Shared,
    rows: impl IntoIterator<Item = &'a FileRow>,
) -> std::io::Result<bool> {
    let notes = rows
        .into_iter()
        .filter(|row| row.written && row.version > 0 && !row.kept_for_its_name());
    let notes: Vec<_> = notes.collect();
    if notes.len() < 2 || notes.iter().all(|row| row.behind) {
        return Ok(false);
    }
    for entry in fs::read_dir(&shared.at)? {
        let name = entry?.file_name().to_string_lossy().to_ascii_lowercase();
        if !name.starts_with('.') && !SYSTEM_NAMES.contains(&name.as_str()) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Why a text the index says `judged` of is not sent.
fn held(judged: Judged) -> Option<Why> {
    match judged {
        Judged::Clear => None,
        Judged::Held => Some(Why::Held),
        Judged::NotYet => Some(Why::NotRead),
    }
}

/// Whether the file `at` the name of `row` is another's: a row kept for its name alone has no file
/// here, so only its own text put back there is its file.
pub(super) fn anothers(row: &FileRow, at: &Path) -> bool {
    row.kept_for_its_name() && fs::read(at).is_ok_and(|held| sha(&held) != row.body_hash)
}

/// Each entry of a walk of the whole folder with the row its file has, none for a new file.
pub(super) fn rows_of<'a>(
    shared: &Shared,
    rows: impl IntoIterator<Item = &'a FileRow>,
    walk: Vec<Entry>,
) -> Vec<(Entry, Option<&'a FileRow>)> {
    let rows: BTreeMap<String, &FileRow> = rows
        .into_iter()
        .map(|row| (row.path.clone(), row))
        .collect();
    let mut folded: HashMap<String, Vec<&FileRow>> = HashMap::new();
    for row in rows.values() {
        folded.entry(fold(&row.path)).or_default().push(row);
    }
    let there = |path: &str| shared.at.join(path).symlink_metadata().is_ok();
    let path = |entry: &Entry| match entry {
        Entry::Note { rel, .. } | Entry::Skipped { rel, .. } => key(rel),
    };
    let on_disk: HashSet<String> = walk.iter().map(path).collect();
    let mut taken = HashSet::new();
    walk.into_iter()
        .map(|entry| {
            let at = path(&entry);
            let row = row_of(&rows, &folded, &on_disk, &taken, &there, &at)
                .filter(|row| !anothers(row, &shared.at.join(&at)));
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

/// The row of the file spelled `path`. A disk may hand a name back in another Unicode form, and one
/// that ignores case keeps the spelling of a folder that was there first, so a row of that form
/// answers when the disk holds no file of its own spelling. `there` says whether a path leads to a
/// file: on a disk that tells case apart it is another file. A file whose own name changed case is
/// renamed. A disk that keeps both forms holds two files, and the second is a new one.
fn row_of<'a>(
    rows: &BTreeMap<String, &'a FileRow>,
    folded: &HashMap<String, Vec<&'a FileRow>>,
    on_disk: &HashSet<String>,
    taken: &HashSet<Id>,
    there: &dyn Fn(&str) -> bool,
    path: &str,
) -> Option<&'a FileRow> {
    let name = |path: &str| composed(path.rsplit('/').next().unwrap_or(path));
    let same =
        |held: &str| composed(held) == composed(path) || (name(held) == name(path) && there(held));
    rows.get(path).copied().or_else(|| {
        folded.get(&fold(path))?.iter().copied().find(|row| {
            !on_disk.contains(&row.path) && !taken.contains(&row.file) && same(&row.path)
        })
    })
}

/// `log` is written into and sent from its own folder alone.
pub(super) fn mapped(
    state: &State,
    log: Id,
    vault: &Vault,
    shared: &Shared,
) -> Result<(), FolderError> {
    let held = state.folder(log)?;
    let at = held.and_then(|held| vault.root.join(held.path).canonicalize().ok());
    if at.as_ref() != Some(&shared.at) {
        return Err(anyhow::anyhow!("the folder is not the one this log is").into());
    }
    Ok(())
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

    use super::{fold, row_of};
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
            behind: false,
        };
        let rows = BTreeMap::from([(held.to_string(), &row)]);
        let folded = HashMap::from([(fold(held), vec![rows[held]])]);
        let there = |_: &str| false;
        let none = HashSet::new();
        let both = HashSet::from([held.to_string(), other.to_string()]);
        let only = HashSet::from([other.to_string()]);
        assert!(row_of(&rows, &folded, &both, &none, &there, other).is_none());
        assert!(row_of(&rows, &folded, &both, &none, &there, held).is_some());
        assert!(row_of(&rows, &folded, &only, &none, &there, other).is_some());
    }
}
