//! Writing a pull into the folder, so that a death at any point loses no edit and sends nothing.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use brain_note::{Entry, Vault};
use brain_platform::fs::{
    BatchWrite, Privacy, archive, can_name, create_new, is_folder, rename_within,
    replace_unchanged_batch,
};
use brain_seal::Act;
use brain_wire::Id;

use super::Conflict;
use super::local::{new_id, renames, rows_of};
use super::names::{
    Shared, aside, conflict_name, fold, in_vault, key, numbered, sha, shared, spells,
};
use super::{Arrived, Excluded, FolderError, Here, LeftOut, Why, excluded, safe_path};
use crate::log::{Applied, Pulled};
use crate::merge::merge;
use crate::state::{FileRow, Intent, Origin, State};

/// The last word of a pull on one file.
#[derive(Default)]
struct Last {
    seq: u64,
    at_ms: u64,
    deleted: bool,
    /// The path of its last put or move.
    path: String,
    /// The body of its last put, none where the pull only moved it.
    body: Option<Vec<u8>>,
    /// Whether this pull holds a put of it.
    put: bool,
}

/// One file to be written: its row, and where it goes from the vault.
struct Write {
    intent: Intent,
    rel: PathBuf,
    merged: Option<Merged>,
}

/// A merge of the person's edit and the arriving version, written in place of that version.
struct Merged {
    text: Vec<u8>,
    /// What the file must still hold for it to be written.
    edit: [u8; 32],
    /// The arriving version, which the row keeps as its merge base once the text is written.
    arrived: Vec<u8>,
}

impl Write {
    /// What the file must hold for this write: none when there is to be no file.
    fn before(&self) -> Option<[u8; 32]> {
        match &self.merged {
            Some(merged) => Some(merged.edit),
            None => self.intent.replaces_hash,
        }
    }
}

/// Writes a pull in three steps: `State::intend` records every row, `replace_unchanged_batch`
/// writes the files, `State::written` marks them and moves the cursor to `pulled.cursor` when none
/// was refused, so a pull of control entries alone writes no file and still moves it. A held pull
/// has no changes and its `cursor` is the one the log already had, so `apply` writes nothing and
/// the cursor stays. It fails when `log::pull` did not raise the high water to `pulled.cursor`,
/// because `State::written` refuses a cursor above it. Returns what became a conflict copy and what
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
    let mapped = state.folder(log)?.and_then(|at| at.canonicalize().ok());
    if mapped.as_ref() != Some(&shared.at) {
        return Err(anyhow::anyhow!("the folder is not the one this log is").into());
    }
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
    let mut run = Run {
        state,
        vault,
        here,
        shared,
        log,
        rows: state
            .files(log)?
            .into_iter()
            .map(|row| (row.file, row))
            .collect(),
        names: HashMap::new(),
        renamed: HashMap::new(),
        writes: Vec::new(),
        settled: Vec::new(),
        held_merges: Vec::new(),
        conflicts: Vec::new(),
        left_out: Vec::new(),
        held: false,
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
    run.settle_renames()?;
    run.settle_copies()?;
    let changed = last_of_each(&pulled.applied);
    run.find_renamed(&changed)?;
    let mut changed: VecDeque<_> = changed
        .into_iter()
        .filter(|(file, last)| {
            // This computer's own change coming back, or one already applied.
            let held = run.rows.get(file);
            !held.is_some_and(|row| row.written && last.seq <= row.version)
        })
        .collect();
    // Where each file goes, none for a delete, so that a name is given up before it is taken.
    let mut going: HashMap<Id, Option<String>> = changed
        .iter()
        .map(|(file, last)| (*file, (!last.deleted).then(|| fold(&last.path))))
        .collect();
    // The names a file could not be taken from: what waits for one is read again with it.
    let mut stuck = HashSet::new();
    let mut waited = 0;
    while let Some((file, last)) = changed.pop_front() {
        let want = fold(&last.path);
        let mut done = Ok(());
        if let Some(by) = run.waits_for(file, &last, &want, &going) {
            if waited <= changed.len() {
                waited += 1;
                changed.push_back((file, last));
                continue;
            }
            // Each waits for another: this one's place is made, and the other goes on from aside.
            done = run.set_aside(by, &want);
            if done.is_ok() {
                changed.push_front((file, last));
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
            done = if deleted {
                run.delete(file)
            } else if stuck.contains(&want) {
                Err(std::io::Error::from(ErrorKind::ResourceBusy).into())
            } else {
                run.place(file, last)
            };
        }
        // One file that cannot be handled is named, and stops no other.
        match done {
            Err(FolderError::Io(_)) => {
                run.failed(&path);
                let old = old.map(|old| fold(&old));
                stuck.extend(old.filter(|old| deleted || *old != want));
            }
            done => done?,
        }
    }
    run.finish(pulled.cursor)
}

/// Each file's last word, in the order of those last changes.
fn last_of_each(applied: &[Applied]) -> Vec<(Id, Last)> {
    let mut found: HashMap<Id, (usize, Last)> = HashMap::new();
    for (order, one) in applied.iter().enumerate() {
        let (file, path, deleted) = match &one.change.act {
            Act::Put { file, path, .. } | Act::Move { file, path, .. } => {
                (Id(*file), Some(path), false)
            }
            Act::Delete { file, .. } => (Id(*file), None, true),
            Act::Canary { .. } => continue,
        };
        let (at, last) = found.entry(file).or_default();
        *at = order;
        last.seq = one.seq;
        last.at_ms = one.at_ms;
        last.deleted = deleted;
        if let Some(path) = path {
            last.path = path.clone();
        }
        if matches!(one.change.act, Act::Put { .. }) {
            last.body = one.body.clone();
            last.put = true;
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
    /// A file could not be handled, so the cursor stays and the pull is read again.
    held: bool,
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
    fn find_renamed(&mut self, changed: &[(Id, Last)]) -> Result<(), FolderError> {
        let met = |(file, last): &(Id, Last)| {
            let there = |at| self.shared.at.join(at).symlink_metadata().is_ok();
            self.rows.contains_key(file) || safe_path(&last.path).is_ok_and(there)
        };
        if !changed.iter().any(met) {
            return Ok(());
        }
        let mut seen = HashSet::new();
        let mut new = Vec::new();
        let walk = Vault::open(&self.shared.at)?.walk().collect();
        for (entry, row) in rows_of(self.rows.values(), walk) {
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

    /// Records a row for a file that already holds `body`.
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
        self.state.intend(self.log, &[row])?;
        self.state.written(self.log, &[file], None)?;
        Ok(())
    }

    /// Names a file the disk refused, and holds the cursor so the pull is read again.
    fn failed(&mut self, path: &str) {
        self.held = true;
        self.left_out.push(LeftOut {
            path: shown(path).into(),
            why: Why::Unreadable,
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

    /// Gives back a name to each file a death left under the one a rename goes by.
    fn settle_renames(&mut self) -> Result<(), FolderError> {
        let unwritten: Vec<FileRow> = self
            .rows
            .values()
            .filter(|row| !row.written)
            .cloned()
            .collect();
        for row in unwritten {
            match self.give_back(&row) {
                Err(FolderError::Io(_)) => self.failed(&row.path),
                done => done?,
            }
        }
        Ok(())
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
        last: &Last,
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
        if !renamed && row.written {
            self.state.unsettle(self.log, id)?;
        }
        let to = self.step_aside(&from)?;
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
        self.state.intend(self.log, &[moved])?;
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

    /// Leaves `file` out of this pull. A row still unwritten is settled as the disk has it, or
    /// it would hold the cursor for good, and nothing of it is sent.
    fn leave(&mut self, file: Id, seq: u64, path: PathBuf, why: Why) -> Result<(), FolderError> {
        self.left_out.push(LeftOut { path, why });
        let Some(row) = self.rows.get(&file).filter(|row| !row.written).cloned() else {
            return Ok(());
        };
        let at = self.renamed.get(&file).unwrap_or(&row.path).clone();
        match read(&self.vault.root.join(in_vault(&self.shared, &at)))? {
            Some(now) if left_by_sync(&row, &now) => {
                self.record(file, &row.path, seq, &now, row.origin)
            }
            Some(now) => {
                self.record_copy(&at, &now)?;
                Ok(self.state.forget_file(self.log, file)?)
            }
            None => Ok(self.state.forget_file(self.log, file)?),
        }
    }

    /// Where a put or a move of `file` goes, and what it leaves on disk.
    fn place(&mut self, file: Id, last: Last) -> Result<(), FolderError> {
        let mut row = self.rows.get(&file).cloned();
        let Ok(safe) = safe_path(&last.path) else {
            let why = Why::Excluded(Excluded::Outside);
            return self.leave(file, last.seq, shown(&last.path).into(), why);
        };
        if !safe.iter().all(|p| p.to_str().is_some_and(can_name)) {
            return self.leave(file, last.seq, safe, Why::CannotWrite);
        }
        let own = row.as_ref().map(|row| row.path.clone());
        // From here the row says where its file is, which is where the person renamed it to.
        if let (Some(row), Some(to)) = (&mut row, self.renamed.get(&file)) {
            row.path = to.clone();
        }
        let here = row.as_ref().map(|row| row.path.clone());
        if own.as_ref() != Some(&last.path) {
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
        if !path.split('/').all(can_name) || self.blocked(&rel) {
            return self.leave(file, last.seq, path.into(), Why::CannotWrite);
        }
        let old = row.as_ref().filter(|row| row.path != at);
        // A move with no new text carries the text of the file it moves.
        let carried = match row.as_ref().filter(|_| !last.put) {
            Some(held) => match held.body.clone() {
                Some(body) => Some(body),
                None => read(&self.vault.root.join(in_vault(&self.shared, &held.path)))?
                    .filter(|now| sha(now) == held.body_hash),
            },
            None => None,
        };
        let Some(body) = last.body.clone().or(carried) else {
            // Its text is not in this pull and not on this computer.
            return self.leave(file, last.seq, path.into(), Why::Unreadable);
        };
        if let Some(why) = excluded(self.vault, &self.here.save, &rel, &body) {
            return self.leave(file, last.seq, path.into(), Why::Excluded(why));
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
            (None, None) => Origin::Received,
            (None, Some(_)) => Origin::Local,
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
        let merged = match (edited, &row, &last.body) {
            (Some(now), Some(row), Some(_)) if old.is_none() || merging(row) => {
                merged(row, &body, now)
            }
            _ => None,
        };
        if let (Some(now), None) = (edited, &merged) {
            self.keep_copy(file, &at, now, last.at_ms)?;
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
            replaces_hash: now.as_deref().map(sha),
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
                Ok::<_, FolderError>(Merged {
                    text,
                    edit: sha(now),
                    arrived,
                })
            })
            .transpose()?;
        if merged.is_none() && now.as_deref().map(sha) == Some(new_hash) {
            self.settled.push(intent);
        } else {
            self.writes.push(Write {
                intent,
                rel,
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

    fn finish(self, cursor: u64) -> Result<Arrived, FolderError> {
        let intents: Vec<Intent> = self
            .writes
            .iter()
            .map(|w| w.intent.clone())
            .chain(self.settled.iter().cloned())
            .collect();
        self.state.intend(self.log, &intents)?;
        #[cfg(test)]
        tests::before_the_batch();

        let checks: Vec<_> = self
            .writes
            .iter()
            .map(|w| {
                let before = w.before();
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
        let mut refused = false;
        let mut left_out = self.left_out;
        for (write, result) in self.writes.iter().zip(results) {
            match result {
                Ok(()) => done.push(write.intent.file),
                Err(_) => {
                    refused = true;
                    // A file saved under the batch is copied by the next pass and is not named.
                    let now = read(&self.vault.root.join(&write.rel));
                    let saved = now.is_ok_and(|n| n.as_deref().map(sha) != write.before());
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
        let cursor = (!refused && !self.held).then_some(cursor);
        self.state.written_with(self.log, &arrived, &done, cursor)?;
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
    use std::path::Path;

    use brain_note::Vault;
    use brain_platform::fs::{Privacy, create_new, write_atomic};
    use brain_seal::{Act, ActorKind, Change};
    use brain_wire::{Head, Id};

    use super::{Applied, Here, Pulled, State, apply};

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

    #[test]
    fn a_file_edited_under_a_batch_stays_unwritten_and_moves_no_cursor() {
        let dir = tempfile::tempdir().unwrap();
        let place = Path::new("vault/team/.keep");
        create_new(dir.path(), place, b"", Privacy::Normal).unwrap();
        let vault = Vault::open(&dir.path().join("vault")).unwrap();
        let state = State::open(&dir.path().join("sync.db")).unwrap();
        let folder = vault.root.join("team");
        let (log, file) = (Id([1; 16]), Id([2; 16]));
        state.set_folder(log, &folder).unwrap();
        state
            .raise_high_water(
                log,
                Head {
                    seq: 1,
                    hash: [1; 32],
                },
            )
            .unwrap();
        let put = Applied {
            seq: 1,
            device: Id([3; 16]),
            at_ms: 0,
            change: Change {
                actor: ActorKind::Unrecorded,
                act: Act::Put {
                    file: file.0,
                    base: None,
                    blob: [0; 32],
                    path: "a.md".into(),
                },
            },
            body: Some(b"theirs\n".to_vec()),
        };
        let pulled = Pulled {
            applied: vec![put],
            cursor: 1,
            skipped: vec![],
            held: false,
        };
        let here = Here {
            save: "team/saved".into(),
            computer: "Desk".into(),
        };
        let at = folder.join("a.md");
        let under = folder.clone();
        EDIT.set(Some(Box::new(move || {
            write_atomic(&under, Path::new("a.md"), b"mine\n", Privacy::Normal).unwrap();
        })));

        apply(&state, &vault, &folder, log, &pulled, &here).unwrap();

        assert_eq!(fs::read_to_string(at).unwrap(), "mine\n");
        assert!(!state.file(log, file).unwrap().unwrap().written);
        assert_eq!(state.cursor(log).unwrap(), 0);
    }

    #[test]
    fn a_file_typed_in_under_a_merge_keeps_the_typing_and_is_copied_next() {
        let dir = tempfile::tempdir().unwrap();
        let place = Path::new("vault/team/.keep");
        create_new(dir.path(), place, b"", Privacy::Normal).unwrap();
        let vault = Vault::open(&dir.path().join("vault")).unwrap();
        let state = State::open(&dir.path().join("sync.db")).unwrap();
        let folder = vault.root.join("team");
        let (log, file) = (Id([1; 16]), Id([2; 16]));
        state.set_folder(log, &folder).unwrap();
        let here = Here {
            save: "team/saved".into(),
            computer: "Desk".into(),
        };
        let arrive = |seq: u64, body: &str| {
            state
                .raise_high_water(log, Head { seq, hash: [1; 32] })
                .unwrap();
            let pulled = Pulled {
                applied: vec![Applied {
                    seq,
                    device: Id([3; 16]),
                    at_ms: 0,
                    change: Change {
                        actor: ActorKind::Unrecorded,
                        act: Act::Put {
                            file: file.0,
                            base: None,
                            blob: [0; 32],
                            path: "a.md".into(),
                        },
                    },
                    body: Some(body.into()),
                }],
                cursor: seq,
                skipped: vec![],
                held: false,
            };
            apply(&state, &vault, &folder, log, &pulled, &here).unwrap()
        };
        let save = |text: &'static str| {
            write_atomic(&folder, Path::new("a.md"), text.as_bytes(), Privacy::Normal).unwrap();
        };
        arrive(1, "- a\n");
        save("- a\n- mine\n");
        let under = folder.clone();
        EDIT.set(Some(Box::new(move || {
            let typed = b"- a\n- mine\n- typed\n";
            write_atomic(&under, Path::new("a.md"), typed, Privacy::Normal).unwrap();
        })));

        arrive(2, "- a\n- theirs\n");
        let at = folder.join("a.md");
        assert_eq!(fs::read_to_string(&at).unwrap(), "- a\n- mine\n- typed\n");
        assert_eq!(state.cursor(log).unwrap(), 1);

        let got = arrive(2, "- a\n- theirs\n");
        let copy = folder.join(&got.conflicts[0].copy);
        assert_eq!(fs::read_to_string(copy).unwrap(), "- a\n- mine\n- typed\n");
        assert_eq!(fs::read_to_string(at).unwrap(), "- a\n- theirs\n");
    }
}
