//! Writing a pull into the folder, so that a death at any point loses no edit and sends nothing.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use brain_note::norm::fold;
use brain_note::{Entry, Vault};
use brain_platform::fs::{
    BatchWrite, Privacy, archive, can_name, create_new, is_folder, rename_within,
    replace_unchanged_batch,
};
use brain_seal::Act;
use brain_wire::Id;

use super::Conflict;
use super::exclude::{by_path, filtered};
use super::local::{anothers, emptied, mapped, new_id, renames, rows_of};
use super::names::{Shared, aside, conflict_name, in_vault, key, numbered, sha, shared, spells};
use super::{Arrived, Excluded, FolderError, Here, LeftOut, Why, excluded, safe_path};
use crate::log::{Applied, Pulled};
use crate::merge::merge;
use crate::state::{FileRow, Intent, Origin, State, Word};

/// One file to be written: its row, and where it goes from the vault.
struct Write {
    intent: Intent,
    rel: PathBuf,
    /// What the file must still hold for it to be written: none when there is to be no file.
    before: Option<[u8; 32]>,
    merged: Option<Merged>,
}

/// A merge of the person's edit and the arriving version, written in place of that version.
struct Merged {
    text: Vec<u8>,
    /// The arriving version, which the row keeps as its merge base once the text is written.
    arrived: Vec<u8>,
}

/// Writes a pull in three steps: `State::intend` records every row, `replace_unchanged_batch`
/// writes the files, `State::written_with` marks them and moves the cursor to `pulled.cursor`, so a
/// pull of control entries alone writes no file and still moves it. What the log says of a file
/// that cannot be written, moved or archived now waits in `State::waiting`, and every later call
/// tries it again: one file never holds the others, in either direction. A held pull
/// has no changes and its `cursor` is the one the log already had, so `apply` writes nothing and
/// the cursor stays. It fails when `log::pull` did not raise the high water to `pulled.cursor`,
/// because `State` refuses a cursor above it. Returns what became a conflict copy and what
/// it left out.
pub fn apply(
    state: &State,
    vault: &Vault,
    folder: &Path,
    log: Id,
    pulled: &Pulled,
    here: &Here,
) -> Result<Arrived, FolderError> {
    let shared = shared(vault, folder)?;
    mapped(state, log, vault, &shared)?;
    // A later grant waits for the wipe of the removal before it, which would delete what it brings.
    if state.wipe(log)?.is_some() {
        return Err(anyhow::anyhow!("a wipe of this folder has not finished").into());
    }
    if pulled.held {
        return Ok(Arrived {
            conflicts: Vec::new(),
            left_out: Vec::new(),
        });
    }
    let files = state.files(log)?;
    // Before anything is written into it, after which it would no longer look emptied.
    if emptied(&shared, &files)? {
        return Err(FolderError::Away);
    }
    let mut run = Run {
        state,
        vault,
        here,
        shared,
        log,
        rows: files.into_iter().map(|row| (row.file, row)).collect(),
        names: HashMap::new(),
        renamed: HashMap::new(),
        writes: Vec::new(),
        settled: Vec::new(),
        held_merges: Vec::new(),
        conflicts: Vec::new(),
        left_out: Vec::new(),
        listed: HashMap::new(),
    };
    let held: Vec<_> = run
        .rows
        .values()
        .map(|r| (r.file, r.path.clone()))
        .collect();
    for (file, path) in held {
        run.promise(file, &path);
    }
    let stranded = run.settle_renames()?;
    run.settle_copies()?;
    // A path no folder can hold says nothing of the file, and what was said before stands.
    let (mut said, refused): (Vec<&Applied>, _) = pulled
        .applied
        .iter()
        .partition(|one| path_of(&one.change.act).is_none_or(|path| safe_path(path).is_ok()));
    for path in refused.iter().filter_map(|one| path_of(&one.change.act)) {
        run.leave_out(path, Why::Excluded(Excluded::Outside));
    }
    // Not this computer's own change coming back, nor one already applied: its file holds that text,
    // and a later move of it brings none.
    said.retain(|one| {
        let row = file_of(&one.change.act).and_then(|file| run.rows.get(&file));
        !row.is_some_and(|row| row.written && one.seq <= row.version)
    });
    let mut words = last_of_each(state.waiting(log)?, &said);
    run.find_renamed(&words)?;
    words.extend(run.settle_wordless(&words, &stranded, pulled.cursor)?);
    // Nor one that waited and has been applied since.
    words.retain(|(file, last)| {
        let held = run.rows.get(file);
        !held.is_some_and(|row| row.written && last.seq <= row.version)
    });
    // Where each file goes, none for a delete, so that a name is given up before it is taken.
    let mut going: HashMap<Id, Option<String>> = words
        .iter()
        .map(|(file, last)| (*file, (!last.deleted).then(|| fold(&last.path))))
        .collect();
    let mut changed: VecDeque<&(Id, Word)> = words.iter().collect();
    let mut waiting = HashSet::new();
    // The names a file could not be taken from: what waits for one is read again with it.
    let mut stuck = HashSet::new();
    let mut waited = 0;
    while let Some(next) = changed.pop_front() {
        let (file, last) = (next.0, &next.1);
        let want = fold(&last.path);
        let mut done = Ok(());
        if let Some(by) = run.waits_for(file, last, &want, &going) {
            if waited <= changed.len() {
                waited += 1;
                changed.push_back(next);
                continue;
            }
            // Each waits for another: this one's place is made, and the other goes on from aside.
            done = run.set_aside(by, &want);
            if done.is_ok() {
                changed.push_front(next);
                continue;
            }
        }
        waited = 0;
        going.remove(&file);
        let old = run.rows.get(&file).map(|row| row.path.clone());
        let path = match &old {
            Some(old) if last.path.is_empty() => old.clone(),
            _ => last.path.clone(),
        };
        let deleted = last.deleted;
        if done.is_ok() {
            done = if stranded.contains(&file) || stuck.contains(&want) {
                Err(std::io::Error::from(ErrorKind::ResourceBusy).into())
            } else if deleted {
                run.delete(file)
            } else {
                run.place(file, last)
            };
        }
        // One file that cannot be handled is named and waits, and stops no other.
        match done {
            Err(FolderError::Io(_)) => {
                waiting.insert(file);
                let why = match deleted {
                    true => Why::Unreadable,
                    false => Why::CannotWrite,
                };
                run.leave_out(&path, why);
                let old = old.map(|old| fold(&old));
                stuck.extend(old.filter(|old| deleted || *old != want));
            }
            done => done?,
        }
    }
    run.finish(&words, waiting, pulled.cursor)
}

fn path_of(act: &Act) -> Option<&String> {
    match act {
        Act::Put { path, .. } | Act::Move { path, .. } => Some(path),
        Act::Delete { .. } | Act::Probe { .. } => None,
    }
}

fn file_of(act: &Act) -> Option<Id> {
    match act {
        Act::Put { file, .. } | Act::Move { file, .. } | Act::Delete { file, .. } => {
            Some(Id(*file))
        }
        Act::Probe { .. } => None,
    }
}

/// Each file's last word in the order it was said, what waited before what this pull brings: a
/// file only moved now keeps the text that waited for it.
fn last_of_each(waited: Vec<(Id, Word)>, applied: &[&Applied]) -> Vec<(Id, Word)> {
    let first = waited.len();
    let waited = waited.into_iter().enumerate();
    let mut found: HashMap<Id, (usize, Word)> = waited
        .map(|(order, (file, word))| (file, (order, word)))
        .collect();
    for (order, one) in applied.iter().enumerate() {
        let (file, path, deleted) = match &one.change.act {
            Act::Put { file, path, .. } | Act::Move { file, path, .. } => {
                (Id(*file), Some(path), false)
            }
            Act::Delete { file, .. } => (Id(*file), None, true),
            Act::Probe { .. } => continue,
        };
        let (at, last) = found.entry(file).or_default();
        *at = first + order;
        last.seq = one.seq;
        last.at_ms = one.at_ms;
        last.deleted = deleted;
        last.path = path.cloned().unwrap_or_default();
        if deleted || matches!(one.change.act, Act::Put { .. }) {
            last.body = one.body.clone();
        }
    }
    let mut ordered: Vec<_> = found.into_iter().collect();
    ordered.sort_by_key(|(_, (at, _))| *at);
    ordered
        .into_iter()
        .map(|(file, (_, last))| (file, last))
        .collect()
}

struct Run<'a> {
    state: &'a State,
    vault: &'a Vault,
    here: &'a Here,
    shared: Shared,
    log: Id,
    rows: HashMap<Id, FileRow>,
    /// The folded form of every name promised to a file, and to which: more than one where the
    /// disk tells apart two names that fold alike.
    names: HashMap<String, HashSet<Id>>,
    /// Where the person renamed a file to, before this computer has sent the rename.
    renamed: HashMap<Id, String>,
    writes: Vec<Write>,
    /// Rows whose file already holds what they say.
    settled: Vec<Intent>,
    /// Rows whose file already holds their merge. They are recorded only as they are marked
    /// written, so a death leaves the row that was there and the merge is made again.
    held_merges: Vec<Intent>,
    conflicts: Vec<Conflict>,
    left_out: Vec<LeftOut>,
    /// What each folder held when it was first looked into.
    listed: HashMap<PathBuf, Vec<String>>,
}

fn read(at: &Path) -> std::io::Result<Option<Vec<u8>>> {
    match fs::read(at) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Whether `row` was recorded for a merge that is not marked written: it still holds the base the
/// person's edit was made on, so its body is not what `body_hash` names, and `replaces_hash` names
/// the merged text.
fn merging(row: &FileRow) -> bool {
    !row.written && row.body.as_deref().is_some_and(|b| sha(b) != row.body_hash)
}

/// The person's unsent edit `now` and the arriving `body` merged over the row's merge base, the
/// version the log took first going first. Only a row that holds the base the edit was made on
/// merges, and only text. The merge is the person's new edit: the next pass sends it as a `Put` on
/// the arriving version, and only this computer, whose edit the log did not take, makes it.
fn merged(row: &FileRow, body: &[u8], now: &[u8]) -> Option<Vec<u8>> {
    let died = merging(row);
    if died && row.replaces_hash == Some(sha(now)) {
        return (sha(body) == row.body_hash).then(|| now.to_vec());
    }
    let base = row.body.as_deref().filter(|_| row.written || died)?;
    let text = |bytes| std::str::from_utf8(bytes).ok();
    let made = merge(text(base)?, text(body)?, text(now)?)?.into_bytes();
    // After a death the file must still be the edit that merge was made of.
    (row.written || row.replaces_hash == Some(sha(&made))).then_some(made)
}

/// Whether the file of `row` still holds what sync put there: an unwritten row's file may hold
/// what it held before, or nothing after a power cut, and neither is an edit of the person's.
fn left_by_sync(row: &FileRow, now: &[u8]) -> bool {
    let held = sha(now);
    held == row.body_hash
        || (!row.written && (now.is_empty() || (!merging(row) && Some(held) == row.replaces_hash)))
}

/// The hidden name a file has between the two steps of a rename of its case.
fn by_name(file: Id) -> String {
    format!(".brain-rename-{}", file.hex())
}

/// A teammate's refused path as status may print it.
fn shown(path: &str) -> String {
    path.replace(char::is_control, "?")
}

impl Run<'_> {
    /// A teammate's delete moves the file into the archive. An edit of this computer's outlives
    /// it, and goes out again as a new file.
    fn delete(&mut self, file: Id) -> Result<(), FolderError> {
        let Some(row) = self.rows.remove(&file) else {
            return Ok(());
        };
        self.release(file, &row.path);
        let path = self.renamed.remove(&file).unwrap_or(row.path.clone());
        self.release(file, &path);
        let rel = in_vault(&self.shared, &path);
        match read(&self.vault.root.join(&rel))? {
            None => {}
            // The row was kept for its name alone, and another file took that.
            Some(_) if anothers(&row, &self.vault.root.join(&rel)) => {}
            Some(now) if left_by_sync(&row, &now) => {
                self.state.unsettle(self.log, row.file)?;
                archive(&self.vault.root, &rel, &self.vault.layout.archive)?;
            }
            Some(now) => {
                self.record_copy(&path, &now)?;
            }
        }
        self.state.forget_file(self.log, file)?;
        Ok(())
    }

    /// Finds the files the person renamed since the last pass, by the rule `local_changes` sends a
    /// move by, when `changed` holds a file this computer has or a name it has a file at.
    fn find_renamed(&mut self, changed: &[(Id, Word)]) -> Result<(), FolderError> {
        let met = |(file, last): &(Id, Word)| {
            let there = |at| self.shared.at.join(at).symlink_metadata().is_ok();
            self.rows.contains_key(file) || safe_path(&last.path).is_ok_and(there)
        };
        if !changed.iter().any(met) {
            return Ok(());
        }
        let mut seen = HashSet::new();
        let mut new = Vec::new();
        let walk = Vault::open(&self.shared.at)?.walk().collect();
        for (entry, row) in rows_of(&self.shared, self.rows.values(), walk) {
            seen.extend(row.map(|row| row.file));
            let (None, Entry::Note { rel, .. }) = (row, entry) else {
                continue;
            };
            let Ok(body) = fs::read(self.shared.at.join(&rel)) else {
                continue;
            };
            let path = key(&rel);
            let rel = in_vault(&self.shared, &path);
            // `local_changes` sends none of an excluded file, so it is no rename to it either.
            if excluded(self.vault, &self.here.save, &rel, &body).is_none() {
                new.push((path, sha(&body)));
            }
        }
        let unseen = self.rows.values().filter(|row| !seen.contains(&row.file));
        self.renamed = renames(&self.shared, unseen, &new).1;
        for (file, path) in self.renamed.clone() {
            self.promise(file, &path);
        }
        Ok(())
    }

    /// Records a row for a file that already holds `body`, which takes nothing new from the log.
    fn record(
        &self,
        file: Id,
        path: &str,
        version: u64,
        body: &[u8],
        origin: Origin,
    ) -> Result<(), FolderError> {
        let row = Intent {
            file,
            path: path.to_string(),
            version,
            body_hash: sha(body),
            replaces_hash: Some(sha(body)),
            body: Some(body.to_vec()),
            origin,
        };
        self.state.rerecord(self.log, &[row])?;
        self.state.written(self.log, &[file], None)?;
        Ok(())
    }

    fn leave_out(&mut self, path: &str, why: Why) {
        self.left_out.push(LeftOut {
            path: shown(path).into(),
            why,
        });
    }

    /// Settles the copies a death left: one is on disk before its row is recorded, so an
    /// unwritten row is written, and a copy that is gone before it was sent is forgotten.
    fn settle_copies(&mut self) -> Result<(), FolderError> {
        let copies: Vec<FileRow> = self
            .rows
            .values()
            .filter(|row| row.version == 0)
            .cloned()
            .collect();
        for row in copies {
            let at = self.vault.root.join(in_vault(&self.shared, &row.path));
            if fs::symlink_metadata(&at).is_err_and(|e| e.kind() == ErrorKind::NotFound) {
                self.state.forget_file(self.log, row.file)?;
                self.rows.remove(&row.file);
                self.release(row.file, &row.path);
            } else if !row.written {
                self.state.written(self.log, &[row.file], None)?;
            }
        }
        Ok(())
    }

    /// Settles each row a death left unwritten and `words` says nothing of, as `settle` does. A
    /// row of an entry past `cursor` is settled once that is read. A stranded file waits, by the
    /// word returned for it, which is what its row says.
    fn settle_wordless(
        &mut self,
        words: &[(Id, Word)],
        stranded: &HashSet<Id>,
        cursor: u64,
    ) -> Result<Vec<(Id, Word)>, FolderError> {
        let said: HashSet<Id> = words.iter().map(|(file, _)| *file).collect();
        let left: Vec<FileRow> = self
            .rows
            .values()
            .filter(|row| !row.written && row.version <= cursor && !said.contains(&row.file))
            .filter(|row| row.version > 0)
            .cloned()
            .collect();
        let mut waits = Vec::new();
        for row in left {
            if stranded.contains(&row.file) {
                let word = Word {
                    seq: row.version,
                    path: row.path,
                    ..Word::default()
                };
                waits.push((row.file, word));
            } else {
                self.settle(&row, row.version)?;
                match self.state.file(self.log, row.file)? {
                    Some(now) => _ = self.rows.insert(row.file, now),
                    None => {
                        self.rows.remove(&row.file);
                        self.release(row.file, &row.path);
                    }
                }
            }
        }
        Ok(waits)
    }

    /// Gives back a name to each file a death left under the one a rename goes by, and returns
    /// those the disk still refuses.
    fn settle_renames(&mut self) -> Result<HashSet<Id>, FolderError> {
        let mut stranded = HashSet::new();
        let unwritten: Vec<FileRow> = self
            .rows
            .values()
            .filter(|row| !row.written)
            .cloned()
            .collect();
        for row in unwritten {
            match self.give_back(&row) {
                Err(FolderError::Io(_)) => {
                    stranded.insert(row.file);
                }
                done => done?,
            }
        }
        Ok(stranded)
    }

    /// The old name, or where a new file has taken it, a numbered one: never left hidden.
    fn give_back(&mut self, row: &FileRow) -> Result<(), FolderError> {
        let by = in_vault(&self.shared, &row.path).with_file_name(by_name(row.file));
        let Some(body) = read(&self.vault.root.join(&by))? else {
            return Ok(());
        };
        let mut n = 1;
        loop {
            let path = numbered(&row.path, n);
            match rename_within(&self.vault.root, &by, &in_vault(&self.shared, &path)) {
                Ok(()) if n == 1 => return Ok(()),
                Ok(()) => return self.follow(row, path, &body),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => n += 1,
                Err(e) => return Err(e.into()),
            }
        }
    }

    /// Keeps the row with its file where it was given back, so its text is not sent a second
    /// time. A file that no longer holds what the row says is the person's own.
    fn follow(&mut self, row: &FileRow, path: String, body: &[u8]) -> Result<(), FolderError> {
        if sha(body) != row.body_hash {
            self.record_copy(&path, body)?;
            // The old name is a new file's now, so this row has no file left.
            self.release(row.file, &row.path);
            self.rows.remove(&row.file);
            return Ok(self.state.forget_file(self.log, row.file)?);
        }
        self.record(row.file, &path, row.version, body, row.origin)?;
        self.release(row.file, &row.path);
        self.promise(row.file, &path);
        if let Some(held) = self.rows.get_mut(&row.file) {
            held.path = path;
            held.written = true;
        }
        Ok(())
    }

    fn promise(&mut self, file: Id, path: &str) {
        self.names.entry(fold(path)).or_default().insert(file);
    }

    /// Frees the name `file` held. Another file that holds it too still does.
    fn release(&mut self, file: Id, path: &str) {
        if let Some(held) = self.names.get_mut(&fold(path)) {
            held.remove(&file);
        }
    }

    /// Records `body`, this computer's own text, at `path` as a file no log entry holds yet. A row already made for it, by a
    /// pass that died, is that row.
    fn record_copy(&mut self, path: &str, body: &[u8]) -> Result<bool, FolderError> {
        let held = sha(body);
        let found = self
            .rows
            .values()
            .find(|row| row.path == path && row.body_hash == held);
        let file = match found {
            // Already sent: there is nothing left to record.
            Some(row) if row.version > 0 && row.written => return Ok(false),
            Some(row) => row.file,
            None => new_id()?,
        };
        self.record(file, path, 0, body, Origin::Local)?;
        self.promise(file, path);
        let row = FileRow {
            log: self.log,
            file,
            path: path.to_string(),
            version: 0,
            body_hash: held,
            replaces_hash: Some(held),
            body: Some(body.to_vec()),
            origin: Origin::Local,
            written: true,
            behind: false,
        };
        self.rows.insert(file, row);
        Ok(true)
    }

    /// Whether a part of the way to `path` is a file, or `path` itself a folder.
    fn blocked(&self, rel: &Path) -> bool {
        let at = self.vault.root.join(rel);
        is_folder(&at)
            || at
                .ancestors()
                .skip(1)
                .take_while(|a| *a != self.shared.at)
                .any(|a| fs::metadata(a).is_ok_and(|m| !m.is_dir()))
    }

    /// The name the disk holds that folds with that of `path` and is spelled another way, other
    /// than `own`, the file being placed.
    fn spelled_otherwise(&mut self, path: &str, own: Option<&str>) -> Option<String> {
        let rel = in_vault(&self.shared, path);
        let (folder, name) = (rel.parent()?, rel.file_name()?);
        let name = name.to_string_lossy().into_owned();
        let at = self.vault.root.join(folder);
        let held = self.listed.entry(at).or_insert_with_key(|at| {
            fs::read_dir(at)
                .into_iter()
                .flatten()
                .filter_map(|e| Some(e.ok()?.file_name().to_string_lossy().into_owned()))
                .collect()
        });
        let own = own.map(|own| own.rsplit('/').next().unwrap_or(own));
        let want = fold(&name);
        if held.contains(&name) {
            return None;
        }
        held.iter()
            .find(|h| Some(h.as_str()) != own && fold(h) == want)
            .cloned()
    }

    /// Whether `path` is promised to another file than `file`.
    fn taken(&self, file: Id, path: &str) -> bool {
        self.names
            .get(&fold(path))
            .is_some_and(|held| held.iter().any(|other| *other != file))
    }

    /// The file at the name `file` takes that this pull is still to move away or delete.
    fn waits_for(
        &self,
        file: Id,
        last: &Word,
        want: &str,
        going: &HashMap<Id, Option<String>>,
    ) -> Option<Id> {
        let stays = |row: &FileRow| row.path == last.path;
        if last.deleted || self.rows.get(&file).is_some_and(stays) {
            return None;
        }
        let leaves = |id: &Id| going.get(id).is_some_and(|to| to.as_deref() != Some(want));
        let held = self.names.get(want)?.iter();
        held.copied().find(|id| *id != file && leaves(id))
    }

    /// Frees `path` for `file`, which the log gave it: a note the log does not name so, one not
    /// sent yet or renamed here since, was named later and takes a number.
    fn make_way(&mut self, file: Id, path: &str, own: Option<&str>) -> Result<(), FolderError> {
        let want = fold(path);
        let held = self.names.get(&want).cloned().unwrap_or_default();
        for id in held.into_iter().filter(|id| *id != file) {
            let unsent = self.rows.get(&id).is_some_and(|row| {
                let renamed = self.renamed.contains_key(&id);
                row.version == 0 || (renamed && fold(&row.path) != want)
            });
            if unsent {
                self.set_aside(id, &want)?;
            }
        }
        if self.taken(file, path) || self.spelled_otherwise(path, own).is_none() {
            return Ok(());
        }
        // What the folder held may have moved in this pull.
        self.listed.clear();
        let Some(other) = self.spelled_otherwise(path, own) else {
            return Ok(());
        };
        let other = match path.rsplit_once('/') {
            Some((folder, _)) => format!("{folder}/{other}"),
            None => other,
        };
        let at = self.vault.root.join(in_vault(&self.shared, &other));
        if fs::symlink_metadata(&at).is_ok_and(|m| m.is_file()) {
            self.step_aside(&other)?;
        }
        Ok(())
    }

    /// Takes the file `id` from the name `want`, and its row and what is to be written to it.
    fn set_aside(&mut self, id: Id, want: &str) -> Result<(), FolderError> {
        let Some(row) = self.rows.get(&id).cloned() else {
            return Ok(());
        };
        let from = match self.renamed.get(&id) {
            // Its file is where the person renamed it to, and only its row says this name.
            Some(to) if fold(to) != want => {
                self.release(id, &row.path);
                return Ok(());
            }
            Some(to) => to.clone(),
            None => row.path.clone(),
        };
        let renamed = self.renamed.contains_key(&id);
        let unsettled = !renamed && row.written;
        if unsettled {
            self.state.unsettle(self.log, id)?;
        }
        let to = self.step_aside(&from).or_else(|e| {
            // Marked again: an unwritten row that nothing waits for would hold the cursor.
            if unsettled {
                self.state.written(self.log, &[id], None)?;
            }
            Err(e)
        })?;
        self.release(id, &from);
        self.promise(id, &to);
        let rel = in_vault(&self.shared, &to);
        for write in self.writes.iter_mut().filter(|w| w.intent.file == id) {
            write.rel = rel.clone();
        }
        if renamed {
            self.renamed.insert(id, to);
            return Ok(());
        }
        let moved = Intent {
            file: id,
            path: to.clone(),
            version: row.version,
            body_hash: row.body_hash,
            replaces_hash: if row.written {
                Some(row.body_hash)
            } else {
                row.replaces_hash
            },
            body: row.body,
            origin: row.origin,
        };
        self.state.rerecord(self.log, &[moved])?;
        if row.written {
            self.state.written(self.log, &[id], None)?;
        }
        if let Some(row) = self.rows.get_mut(&id) {
            row.path = to;
        }
        Ok(())
    }

    /// Renames the file at `from` to its first numbered name that is free, and returns that.
    fn step_aside(&mut self, from: &str) -> Result<String, FolderError> {
        self.listed.clear();
        let promised = |path: &str| self.names.get(&fold(path)).is_some_and(|n| !n.is_empty());
        Ok(aside(self.vault, &self.shared, from, promised)?)
    }

    /// Leaves the `last` word of `file` out of this pull. One that brought a text puts what is here
    /// behind the log, but for a file that holds that very text, as after a push whose answer was
    /// lost; one with none says nothing newer of the text. A row still unwritten is
    /// settled as the disk has it, or it would hold the cursor for good, and nothing of it is sent.
    fn leave(&mut self, file: Id, last: &Word, path: PathBuf, why: Why) -> Result<(), FolderError> {
        self.left_out.push(LeftOut { path, why });
        // Before the row is settled at this version, so that no death leaves it saying that
        // unmarked.
        if let (Some(row), Some(body)) = (self.rows.get(&file), &last.body) {
            let at = self.renamed.get(&file).unwrap_or(&row.path);
            let now = read(&self.vault.root.join(in_vault(&self.shared, at)));
            if now.is_ok_and(|now| now.as_ref() == Some(body)) {
                let intent = Intent {
                    file,
                    path: row.path.clone(),
                    version: last.seq,
                    body_hash: sha(body),
                    replaces_hash: Some(sha(body)),
                    body: Some(body.clone()),
                    origin: row.origin,
                };
                self.state.intend(self.log, &[intent])?;
                return Ok(self.state.written(self.log, &[file], None)?);
            }
            self.state.fall_behind(self.log, file)?;
        }
        match self.rows.get(&file).filter(|row| !row.written).cloned() {
            Some(row) => self.settle(&row, last.seq),
            None => Ok(()),
        }
    }

    /// Marks an unwritten row as the disk has its file, at `seq`. A file that cannot be read holds
    /// what it held before, as far as anyone knows, and never stops the pass.
    fn settle(&mut self, row: &FileRow, seq: u64) -> Result<(), FolderError> {
        let at = self.renamed.get(&row.file).unwrap_or(&row.path).clone();
        match (
            read(&self.vault.root.join(in_vault(&self.shared, &at))),
            row.replaces_hash,
        ) {
            (Ok(Some(now)), _) if left_by_sync(row, &now) => {
                self.record(row.file, &row.path, seq, &now, row.origin)
            }
            (Ok(Some(now)), _) => {
                self.record_copy(&at, &now)?;
                Ok(self.state.forget_file(self.log, row.file)?)
            }
            (Err(_), Some(held)) => {
                let intent = Intent {
                    file: row.file,
                    path: row.path.clone(),
                    version: seq,
                    body_hash: held,
                    replaces_hash: None,
                    body: None,
                    origin: row.origin,
                };
                self.state.rerecord(self.log, &[intent])?;
                Ok(self.state.written(self.log, &[row.file], None)?)
            }
            (Ok(None) | Err(_), _) => Ok(self.state.forget_file(self.log, row.file)?),
        }
    }

    /// Where a put or a move of `file` goes, and what it leaves on disk.
    fn place(&mut self, file: Id, last: &Word) -> Result<(), FolderError> {
        let mut row = self.rows.get(&file).cloned();
        let safe = PathBuf::from(&last.path);
        if !safe.iter().all(|p| p.to_str().is_some_and(can_name)) {
            return self.leave(file, last, safe, Why::CannotWrite);
        }
        // Before any note here makes way for one that is never written.
        let rel = in_vault(&self.shared, &last.path);
        if let Some(why) = by_path(self.vault, &self.here.save, &rel) {
            return self.leave(file, last, safe, Why::Excluded(why));
        }
        let own = row.as_ref().map(|row| row.path.clone());
        // From here the row says where its file is, which is where the person renamed it to.
        if let (Some(row), Some(to)) = (&mut row, self.renamed.get(&file)) {
            row.path = to.clone();
        }
        let here = row.as_ref().map(|row| row.path.clone());
        // A row kept for its name has no file here, so another may have been renamed onto it.
        let gone = row.as_ref().is_some_and(FileRow::kept_for_its_name);
        if gone || own.as_ref() != Some(&last.path) {
            self.make_way(file, &last.path, here.as_deref())?;
        }
        let path = match &own {
            // A number sync gave it stays while another file still holds the plain name.
            Some(own)
                if *own == last.path
                    || (spells(own, &last.path) && self.taken(file, &last.path)) =>
            {
                own.clone()
            }
            _ => (1..)
                .map(|n| numbered(&last.path, n))
                .find(|p| {
                    !self.taken(file, p) && self.spelled_otherwise(p, here.as_deref()).is_none()
                })
                .unwrap_or_else(|| last.path.clone()),
        };
        // The team kept the name, so the text lands on the file where the person renamed it to. The
        // row keeps the team's name, and `local_changes` sends the rename.
        let at = match &here {
            Some(here) if own.as_ref() == Some(&path) => here.clone(),
            _ => path.clone(),
        };
        let rel = in_vault(&self.shared, &at);
        if !path.split('/').all(can_name) {
            return self.leave(file, last, path.into(), Why::CannotWrite);
        }
        if self.blocked(&rel) {
            return Err(std::io::Error::from(ErrorKind::ResourceBusy).into());
        }
        // Another file at a name kept for a note that is gone is not that note's file.
        let old = row
            .as_ref()
            .filter(|row| row.path != at && !anothers(row, &self.shared.at.join(&row.path)));
        // A move with no new text carries the text of the file it moves.
        let carried = match row.as_ref().filter(|_| last.body.is_none()) {
            Some(held) => match held.body.clone() {
                Some(body) => Some(body),
                None => read(&self.vault.root.join(in_vault(&self.shared, &held.path)))?
                    .filter(|now| sha(now) == held.body_hash),
            },
            None => None,
        };
        let Some(body) = last.body.clone().or(carried) else {
            // Its text is not in this pull and not on this computer.
            return self.leave(file, last, path.into(), Why::Unreadable);
        };
        if let Some(why) = excluded(self.vault, &self.here.save, &rel, &body) {
            return self.leave(file, last, path.into(), Why::Excluded(why));
        }
        if let Some(own) = own.filter(|own| *own != path) {
            self.release(file, &own);
        }
        if let Some(old) = old {
            self.move_away(old, &rel)?;
        }

        let new_hash = sha(&body);
        let now = read(&self.vault.root.join(&rel))?;
        let origin = match (&row, &now) {
            // Sync's own bytes over an edit make the file a received one again.
            (Some(row), now)
                if row.origin == Origin::Edited && now.as_deref().map(sha) != Some(new_hash) =>
            {
                Origin::Received
            }
            (Some(row), _) => row.origin,
            // A file that held this very text before it had a row is the person's own.
            (None, Some(now)) if sha(now) == new_hash => Origin::Local,
            (None, _) => Origin::Received,
        };
        // What sync may write over: nothing, or what it put or meant to put there itself.
        let ours = |now: &[u8]| {
            now.is_empty()
                || sha(now) == new_hash
                || row.as_ref().is_some_and(|row| {
                    sha(now) == row.body_hash
                        || (!row.written && !merging(row) && Some(sha(now)) == row.replaces_hash)
                })
        };
        let edited = now.as_deref().filter(|now| !ours(now));
        // An edit that is never sent is never merged either: the merged text might be. A merge that is
        // on disk already stays.
        let open = |now: &[u8]| {
            let made = |row: &FileRow| merging(row) && row.replaces_hash == Some(sha(now));
            (!filtered(now) || row.as_ref().is_some_and(made))
                && excluded(self.vault, &self.here.save, &rel, now).is_none()
        };
        let merged = match (edited, &row, &last.body) {
            (Some(now), Some(row), Some(_)) if open(now) && (old.is_none() || merging(row)) => {
                merged(row, &body, now)
            }
            _ => None,
        };
        let before = now.as_deref().map(sha);
        // What the row says sync may write over. A text that had to be copied stays the person's, so
        // that after a refused write or a death it is copied again.
        let mut replaces_hash = before;
        if let (Some(now), None) = (edited, &merged) {
            self.keep_copy(file, &at, now, last.at_ms)?;
            replaces_hash = None;
        }
        // A merge that adds to the arriving version holds this computer's text.
        let origin = match (&merged, &row) {
            (Some(text), Some(row)) if *text != body => match row.origin {
                Origin::Received => Origin::Edited,
                kept => kept,
            },
            _ => origin,
        };
        self.promise(file, &path);
        let mut intent = Intent {
            file,
            path,
            version: last.seq,
            body_hash: new_hash,
            replaces_hash,
            body: Some(body),
            origin,
        };
        if merged.is_some() && merged == now {
            intent.replaces_hash = None;
            self.held_merges.push(intent);
            return Ok(());
        }
        let merged = merged
            .zip(now.as_deref())
            .zip(row)
            .map(|((text, now), row)| {
                // The agent that wrote the edit is still the writer of what it became.
                let mark = key(&rel);
                if self.state.is_agent_write(&mark, sha(now))? {
                    self.state.record_agent_write(&mark, sha(&text))?;
                }
                let arrived = intent.body.take().unwrap_or_default();
                intent.replaces_hash = Some(sha(&text));
                intent.body = row.body;
                Ok::<_, FolderError>(Merged { text, arrived })
            })
            .transpose()?;
        if merged.is_none() && before == Some(new_hash) {
            self.settled.push(intent);
        } else {
            self.writes.push(Write {
                intent,
                rel,
                before,
                merged,
            });
        }
        Ok(())
    }

    /// Renames the file of `row` to `to`, only while it holds what sync left and `to` is free. An
    /// edited one stays where it is, and goes out again as a new file.
    fn move_away(&mut self, row: &FileRow, to: &Path) -> Result<(), FolderError> {
        let from = in_vault(&self.shared, &row.path);
        self.release(row.file, &row.path);
        // A disk that takes the two names for one file renames it by way of a third.
        let to_name = to.to_string_lossy().replace('\\', "/");
        if fold(&to_name) == fold(&from.to_string_lossy().replace('\\', "/")) {
            return self.respell(row, &from, to);
        }
        match read(&self.vault.root.join(&from))? {
            Some(now) if left_by_sync(row, &now) => {
                self.state.unsettle(self.log, row.file)?;
                match rename_within(&self.vault.root, &from, to) {
                    Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e.into()),
                    // Something is at the new name: the old file is archived, and the new name
                    // is settled as any other.
                    Err(_) => {
                        archive(&self.vault.root, &from, &self.vault.layout.archive)?;
                    }
                    Ok(()) => {}
                }
            }
            Some(now) => {
                self.record_copy(&row.path, &now)?;
            }
            None => {}
        }
        Ok(())
    }

    /// Changes only the case or Unicode form of a name. An edit made here goes with the file and
    /// is copied like any other before it is written over.
    fn respell(&mut self, row: &FileRow, from: &Path, to: &Path) -> Result<(), FolderError> {
        if read(&self.vault.root.join(from))?.is_none() {
            return Ok(());
        }
        self.state.unsettle(self.log, row.file)?;
        let by = from.with_file_name(by_name(row.file));
        rename_within(&self.vault.root, from, &by)?;
        let Err(e) = rename_within(&self.vault.root, &by, to) else {
            return Ok(());
        };
        rename_within(&self.vault.root, &by, from)?;
        if e.kind() != ErrorKind::AlreadyExists {
            return Err(e.into());
        }
        // Another file holds the new spelling: the old one is left as `move_away` leaves it.
        match read(&self.vault.root.join(from))? {
            Some(now) if left_by_sync(row, &now) => {
                archive(&self.vault.root, from, &self.vault.layout.archive)?;
            }
            Some(now) => {
                self.record_copy(&row.path, &now)?;
            }
            None => {}
        }
        Ok(())
    }

    /// Copies what this computer had at `path` beside it, durably, before anything is meant to be
    /// written over it. A copy already made of the same text is used again.
    fn keep_copy(
        &mut self,
        file: Id,
        path: &str,
        now: &[u8],
        at_ms: u64,
    ) -> Result<(), FolderError> {
        let name = conflict_name(path, &self.here.computer, at_ms);
        let mut n = 1;
        let copy = loop {
            let copy = numbered(&name, n);
            n += 1;
            let rel = in_vault(&self.shared, &copy);
            match create_new(&self.vault.root, &rel, now, Privacy::Normal) {
                Ok(()) => break copy,
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                    if read(&self.vault.root.join(&rel))?.as_deref() == Some(now) {
                        break copy;
                    }
                }
                Err(e) => return Err(e.into()),
            }
        };
        if self.record_copy(&copy, now)? {
            self.conflicts.push(Conflict {
                file,
                kept: path.into(),
                copy: copy.into(),
            });
        }
        Ok(())
    }

    /// `waiting` are the files of `words` that could not be handled.
    fn finish(
        self,
        words: &[(Id, Word)],
        mut waiting: HashSet<Id>,
        cursor: u64,
    ) -> Result<Arrived, FolderError> {
        // A move brings no text, so a row behind the log is no less so for one.
        let brought: HashSet<Id> = words
            .iter()
            .filter(|(_, word)| word.body.is_some())
            .map(|(file, _)| *file)
            .collect();
        let (taken, carried): (Vec<Intent>, Vec<Intent>) = self
            .writes
            .iter()
            .map(|w| w.intent.clone())
            .chain(self.settled.iter().cloned())
            .partition(|intent| brought.contains(&intent.file));
        self.state.intend(self.log, &taken)?;
        self.state.rerecord(self.log, &carried)?;
        #[cfg(test)]
        tests::before_the_batch();

        let checks: Vec<_> = self
            .writes
            .iter()
            .map(|w| {
                let before = w.before;
                move |now: Option<&[u8]>| now.map(sha) == before
            })
            .collect();
        let batch: Vec<BatchWrite<'_>> = self
            .writes
            .iter()
            .zip(&checks)
            .map(|(w, unchanged)| BatchWrite {
                rel: &w.rel,
                unchanged,
                bytes: match &w.merged {
                    Some(merged) => &merged.text,
                    None => w.intent.body.as_deref().unwrap_or_default(),
                },
            })
            .collect();
        let results = replace_unchanged_batch(&self.vault.root, &batch, Privacy::Normal);

        let mut done: Vec<Id> = self.settled.iter().map(|i| i.file).collect();
        let mut left_out = self.left_out;
        // A write that was refused leaves the row as it was before the intent, but for the path,
        // which is where the file now is: what waits is done again from the same base.
        let mut back = Vec::new();
        for (write, result) in self.writes.iter().zip(results) {
            match result {
                Ok(()) => done.push(write.intent.file),
                Err(_) => {
                    waiting.insert(write.intent.file);
                    let held = self.rows.get(&write.intent.file);
                    if let Some(row) = held.filter(|row| row.written) {
                        back.push(Intent {
                            file: row.file,
                            path: write.intent.path.clone(),
                            version: row.version,
                            body_hash: row.body_hash,
                            replaces_hash: row.replaces_hash,
                            body: row.body.clone(),
                            origin: row.origin,
                        });
                    }
                    // A file saved under the batch is copied by the next pass and is not named.
                    let now = read(&self.vault.root.join(&write.rel));
                    let saved = now.is_ok_and(|n| n.as_deref().map(sha) != write.before);
                    if !saved {
                        left_out.push(LeftOut {
                            path: write.intent.path.clone().into(),
                            why: Why::CannotWrite,
                        });
                    }
                }
            }
        }
        // A merged row takes the arriving version as its base before it is marked written.
        done.extend(self.held_merges.iter().map(|i| i.file));
        let mut arrived: Vec<Intent> = self
            .writes
            .iter()
            .filter(|w| done.contains(&w.intent.file))
            .filter_map(|w| {
                let merged = w.merged.as_ref()?;
                Some(Intent {
                    replaces_hash: None,
                    body: Some(merged.arrived.clone()),
                    ..w.intent.clone()
                })
            })
            .collect();
        arrived.extend(self.held_merges);
        done.extend(back.iter().map(|i| i.file));
        let waiting: Vec<(Id, Word)> = words
            .iter()
            .filter(|(file, _)| waiting.contains(file))
            .cloned()
            .collect();
        self.state
            .written_with(self.log, &arrived, &back, &done, &waiting, cursor)?;
        Ok(Arrived {
            conflicts: self.conflicts,
            left_out,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::fs;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::path::{Path, PathBuf};

    use brain_note::Vault;
    use brain_platform::fs::{Privacy, create_new, remove, rename_within, write_atomic};
    use brain_seal::{Act, ActorKind, Change};
    use brain_wire::{Head, Id};

    use super::{Applied, Arrived, Here, Intent, Origin, Pulled, State, apply, sha};
    use crate::folder::{Judged, local_changes};
    use crate::log::Local;
    use crate::state::VaultFolder;

    type Edit = Box<dyn FnOnce()>;

    thread_local! {
        static EDIT: RefCell<Option<Edit>> = const { RefCell::new(None) };
    }

    /// Where a test saves a file under a pass: its intent is recorded and it is not yet written.
    pub(super) fn before_the_batch() {
        if let Some(edit) = EDIT.take() {
            edit();
        }
    }

    const LOG: Id = Id([1; 16]);
    const FILE: Id = Id([2; 16]);

    /// A vault with the shared folder `team`, and its `sync.db`.
    struct Desk {
        _dir: tempfile::TempDir,
        vault: Vault,
        state: State,
        folder: PathBuf,
        here: Here,
    }

    impl Desk {
        fn new() -> Desk {
            let dir = tempfile::tempdir().unwrap();
            let place = Path::new("vault/team/.keep");
            create_new(dir.path(), place, b"", Privacy::Normal).unwrap();
            let vault = Vault::open(&dir.path().join("vault")).unwrap();
            let state = State::open(&dir.path().join("sync.db")).unwrap();
            let folder = vault.root.join("team");
            let at = VaultFolder {
                vault: "v",
                root: &vault.root,
                path: Path::new("team"),
            };
            state.set_folder(LOG, at).unwrap();
            let here = Here {
                save: "team/saved".into(),
                computer: "Desk".into(),
            };
            Desk {
                _dir: dir,
                vault,
                state,
                folder,
                here,
            }
        }

        fn pull(&self, cursor: u64, applied: Vec<Applied>) -> Arrived {
            let head = Head {
                seq: cursor,
                hash: [1; 32],
            };
            self.state.raise_high_water(LOG, head).unwrap();
            let pulled = Pulled {
                applied,
                cursor,
                skipped: vec![],
                held: false,
                more: false,
            };
            apply(
                &self.state,
                &self.vault,
                &self.folder,
                LOG,
                &pulled,
                &self.here,
            )
            .unwrap()
        }

        /// A teammate's put of `FILE`, or its move where there is no body.
        fn arrive(&self, seq: u64, path: &str, body: Option<&str>) -> Arrived {
            let (file, path) = (FILE.0, path.to_string());
            let act = match body {
                Some(_) => Act::Put {
                    file,
                    base: None,
                    blob: [0; 32],
                    path,
                },
                None => Act::Move {
                    file,
                    base: seq - 1,
                    path,
                },
            };
            self.hear(seq, act, body)
        }

        /// One entry of a teammate's, pulled on its own.
        fn hear(&self, seq: u64, act: Act, body: Option<&str>) -> Arrived {
            let one = Applied {
                seq,
                device: Id([3; 16]),
                at_ms: 0,
                change: Change {
                    actor: ActorKind::Unrecorded,
                    act,
                },
                body: body.map(|b| b.as_bytes().to_vec()),
            };
            self.pull(seq, vec![one])
        }

        /// Dies under the next write of a put: its intent is recorded and no file is written.
        fn die_in_a_put(&self, seq: u64, path: &str, body: &str) {
            EDIT.set(Some(Box::new(|| panic!("the computer dies here"))));
            let put = || self.arrive(seq, path, Some(body));
            assert!(catch_unwind(AssertUnwindSafe(put)).is_err());
        }

        /// The next pass, with nothing new in the log.
        fn retry(&self) -> Arrived {
            self.pull(self.state.cursor(LOG).unwrap(), vec![])
        }

        fn changes(&self) -> Vec<Local> {
            let judge = |_: &Path, _: [u8; 32]| Judged::Clear;
            let found = local_changes(
                &self.state,
                &self.vault,
                &self.folder,
                LOG,
                &self.here,
                &judge,
            );
            found.unwrap().changes
        }

        fn save(&self, name: &str, text: &str) {
            write_atomic(
                &self.folder,
                Path::new(name),
                text.as_bytes(),
                Privacy::Normal,
            )
            .unwrap();
        }

        /// Saves `text` as `name` under the next write, which is then refused.
        fn save_under_the_next_write(&self, name: &'static str, text: &'static str) {
            let under = self.folder.clone();
            EDIT.set(Some(Box::new(move || {
                write_atomic(&under, Path::new(name), text.as_bytes(), Privacy::Normal).unwrap();
            })));
        }

        /// Has the next write into `s` refused with the note there as it was: until `let_write`,
        /// that folder is moved aside and a plain file stands in its place.
        fn refuse_the_next_write(&self) {
            let root = self.vault.root.clone();
            EDIT.set(Some(Box::new(move || {
                rename_within(&root, Path::new("team/s"), Path::new("team/aside")).unwrap();
                create_new(&root, Path::new("team/s"), b"", Privacy::Normal).unwrap();
            })));
        }

        fn let_write(&self) {
            remove(&self.folder.join("s")).unwrap();
            let (aside, back) = (Path::new("team/aside"), Path::new("team/s"));
            rename_within(&self.vault.root, aside, back).unwrap();
        }

        fn read(&self, name: &str) -> String {
            fs::read_to_string(self.folder.join(name)).unwrap()
        }

        fn files(&self) -> Vec<String> {
            let names = fs::read_dir(&self.folder).unwrap();
            let mut names: Vec<String> = names
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .filter(|name| name != ".keep")
                .collect();
            names.sort();
            names
        }
    }

    #[test]
    fn a_file_edited_under_a_batch_stays_unwritten_and_waits() {
        let d = Desk::new();
        d.save_under_the_next_write("a.md", "mine\n");

        d.arrive(1, "a.md", Some("theirs\n"));

        assert_eq!(d.read("a.md"), "mine\n");
        assert!(!d.state.file(LOG, FILE).unwrap().unwrap().written);
        assert_eq!(d.state.waiting(LOG).unwrap().len(), 1);
        assert_eq!(d.state.cursor(LOG).unwrap(), 1);
    }

    #[test]
    fn a_file_typed_in_under_a_merge_keeps_the_typing_and_is_merged_next() {
        let d = Desk::new();
        d.arrive(1, "a.md", Some("- a\n"));
        d.save("a.md", "- a\n- mine\n");
        d.save_under_the_next_write("a.md", "- a\n- mine\n- typed\n");

        d.arrive(2, "a.md", Some("- a\n- theirs\n"));
        assert_eq!(d.read("a.md"), "- a\n- mine\n- typed\n");
        assert_eq!(d.state.waiting(LOG).unwrap().len(), 1);

        let got = d.retry();
        assert!(got.conflicts.is_empty(), "{:?}", got.conflicts);
        assert_eq!(d.read("a.md"), "- a\n- theirs\n- mine\n- typed\n");
    }

    #[test]
    fn an_edit_saved_under_a_write_is_merged_at_the_retry() {
        let d = Desk::new();
        d.arrive(1, "a.md", Some("- a\n"));
        d.save_under_the_next_write("a.md", "- a\n- mine\n");

        d.arrive(2, "a.md", Some("- a\n- theirs\n"));
        let got = d.retry();

        assert!(got.conflicts.is_empty(), "{:?}", got.conflicts);
        assert_eq!(d.read("a.md"), "- a\n- theirs\n- mine\n");
    }

    /// The file has moved, so the row is put back at its new name, or it would be sent as new.
    #[test]
    fn a_note_moved_by_a_teammate_whose_write_is_refused_is_at_its_new_name() {
        let d = Desk::new();
        d.arrive(1, "a.md", Some("- a\n"));
        d.save_under_the_next_write("c.md", "- a\n- typed\n");

        d.arrive(2, "c.md", Some("- a\n- theirs\n"));
        assert_eq!(d.changes(), []);
        d.retry();

        assert_eq!(d.files(), ["c.md"]);
        assert_eq!(d.read("c.md"), "- a\n- theirs\n- typed\n");
    }

    /// A row that was not written before is not marked written by the refusal, or the version
    /// that waits would be taken for one already here.
    #[test]
    fn a_refused_write_of_an_unwritten_row_is_still_tried_again() {
        let d = Desk::new();
        d.arrive(1, "a.md", Some("one\n"));
        let died = Intent {
            file: FILE,
            path: "a.md".into(),
            version: 2,
            body_hash: sha(b"two\n"),
            replaces_hash: Some(sha(b"one\n")),
            body: Some("two\n".into()),
            origin: Origin::Received,
        };
        d.state.intend(LOG, &[died]).unwrap();
        d.save_under_the_next_write("a.md", "typed\n");

        d.arrive(2, "a.md", Some("two\n"));
        d.retry();

        assert_eq!(d.read("a.md"), "two\n");
    }

    #[test]
    fn a_copy_deleted_after_a_refused_write_is_made_again() {
        let d = Desk::new();
        d.arrive(1, "s/a.md", Some("one\n"));
        d.save("s/a.md", "mine\n");
        d.refuse_the_next_write();

        let got = d.arrive(2, "s/a.md", Some("theirs\n"));
        d.let_write();
        assert_eq!(d.read("s/a.md"), "mine\n");
        // Two files with one text, and the person deletes the copy.
        remove(&d.folder.join(&got.conflicts[0].copy)).unwrap();

        let got = d.retry();
        assert_eq!(d.read("s/a.md"), "theirs\n");
        let copy = got.conflicts[0].copy.to_str().unwrap();
        assert_eq!(d.read(copy), "mine\n");
    }

    #[derive(Debug, Clone, Copy)]
    enum Stop {
        Refusal,
        Death,
    }

    /// The person's own `s/a.md`, which no log holds yet, and a teammate's of that name whose
    /// write is stopped. The copy made of theirs is then deleted, as one of two files of one text.
    fn stopped_over_ones_own(stop: Stop) -> Desk {
        let d = Desk::new();
        let own = Path::new("team/s/a.md");
        create_new(&d.vault.root, own, b"mine\n", Privacy::Normal).unwrap();
        match stop {
            Stop::Refusal => {
                d.refuse_the_next_write();
                d.arrive(1, "s/a.md", Some("theirs\n"));
                d.let_write();
            }
            Stop::Death => d.die_in_a_put(1, "s/a.md", "theirs\n"),
        }
        assert_eq!(d.read("s/a.md"), "mine\n");
        let rows = d.state.files(LOG).unwrap();
        let copy = rows.iter().find(|row| row.version == 0).unwrap();
        remove(&d.folder.join(&copy.path)).unwrap();
        d
    }

    #[test]
    fn a_copy_of_ones_own_unsent_note_is_made_again_after_a_stopped_write() {
        for stop in [Stop::Refusal, Stop::Death] {
            let d = stopped_over_ones_own(stop);
            // After a death the cursor has not moved, so the log says it again.
            let got = match stop {
                Stop::Refusal => d.retry(),
                Stop::Death => d.arrive(1, "s/a.md", Some("theirs\n")),
            };
            assert_eq!(d.read("s/a.md"), "theirs\n", "{stop:?}");
            assert_eq!(got.conflicts.len(), 1, "{stop:?}");
            let copy = got.conflicts[0].copy.to_str().unwrap();
            assert_eq!(d.read(copy), "mine\n", "{stop:?}");
        }
    }

    #[test]
    fn a_teammates_delete_after_a_stopped_write_leaves_ones_own_note() {
        for stop in [Stop::Refusal, Stop::Death] {
            let d = stopped_over_ones_own(stop);
            let file = FILE.0;
            d.hear(2, Act::Delete { file, base: 1 }, None);
            assert_eq!(d.read("s/a.md"), "mine\n", "{stop:?}");
            let found = d.changes();
            assert_eq!(found.len(), 1, "{found:?}");
            let one = &found[0];
            assert_eq!((one.base, one.path.as_str()), (None, "s/a.md"));
        }
    }

    #[test]
    fn a_renamed_note_whose_write_is_refused_is_still_sent_as_moved() {
        let d = Desk::new();
        d.arrive(1, "s/a.md", Some("one\n"));
        let (from, to) = (Path::new("team/s/a.md"), Path::new("team/s/b.md"));
        rename_within(&d.vault.root, from, to).unwrap();
        d.refuse_the_next_write();

        d.arrive(2, "s/a.md", Some("two\n"));
        d.let_write();
        d.retry();

        assert_eq!(d.read("s/b.md"), "two\n");
        let found = d.changes();
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!((found[0].moved, found[0].path.as_str()), (true, "s/b.md"));
    }

    /// The row put back keeps what it was behind.
    #[test]
    fn a_note_behind_stays_so_when_the_write_of_a_move_is_refused() {
        let d = Desk::new();
        d.arrive(1, "s/a.md", Some("one\n"));
        d.arrive(2, "s/a.md", Some("---\nvisibility: private\n---\nnewer\n"));
        d.save("s/a.md", "mine\n");
        d.refuse_the_next_write();

        d.arrive(3, "s/c.md", None);
        d.let_write();
        d.retry();
        assert_eq!(d.read("s/c.md"), "one\n");
        d.save("s/c.md", "mine too\n");

        let found = d.changes();
        let of_c = found.iter().find(|c| c.path.starts_with("s/c")).unwrap();
        assert_eq!(of_c.base, None, "{found:?}");
    }
}
