//! Writing a pull into the folder, so that a death at any point loses no edit and sends nothing.

use std::collections::HashMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use brain_note::Vault;
use brain_platform::fs::{
    BatchWrite, Privacy, archive, can_name, create_new, rename_within, replace_unchanged_batch,
};
use brain_seal::Act;
use brain_wire::Id;

use super::Conflict;
use super::local::new_id;
use super::names::{Shared, conflict_name, fold, in_vault, numbered, sha, shared, spells};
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
}

/// One file to be written: its row, and where it goes from the vault.
struct Write {
    intent: Intent,
    rel: PathBuf,
    /// A merge of the person's edit and the arriving version, written in place of the row's body,
    /// and what the file must still hold for it to be written.
    merged: Option<(Vec<u8>, [u8; 32])>,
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
        writes: Vec::new(),
        settled: Vec::new(),
        conflicts: Vec::new(),
        left_out: Vec::new(),
    };
    run.names = run
        .rows
        .values()
        .map(|row| (fold(&row.path), row.file))
        .collect();
    // A copy's file is on disk before its row is recorded, so one left unwritten by a death is
    // written, and would hold the cursor for good.
    for row in run.rows.values_mut() {
        if row.version == 0 && !row.written {
            state.written(log, &[row.file], None)?;
            row.written = true;
        }
    }
    for (file, last) in last_of_each(&pulled.applied) {
        let held = run.rows.get(&file);
        // This computer's own change coming back, or one already applied.
        if held.is_some_and(|row| row.written && last.seq <= row.version) {
            continue;
        }
        if last.deleted {
            run.delete(file)?;
        } else {
            run.place(file, last)?;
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
    /// The folded form of every name promised to a file, and which.
    names: HashMap<String, Id>,
    writes: Vec<Write>,
    /// Rows whose file already holds what they say.
    settled: Vec<Intent>,
    conflicts: Vec<Conflict>,
    left_out: Vec<LeftOut>,
}

fn read(at: &Path) -> std::io::Result<Option<Vec<u8>>> {
    match fs::read(at) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// The person's unsent edit `now` and the arriving `body` merged over the row's merge base, the
/// version the log took first going first. Only a row on disk as it says has a base the edit was
/// made on, and only text merges. The merge is the person's new edit: the next pass sends it as a
/// `Put` on the arriving version, and only this computer, whose edit the log did not take, makes it.
fn merged(row: &FileRow, body: &[u8], now: &[u8]) -> Option<Vec<u8>> {
    let base = row.body.as_deref().filter(|_| row.written)?;
    let text = |bytes| std::str::from_utf8(bytes).ok();
    merge(text(base)?, text(body)?, text(now)?).map(String::into_bytes)
}

/// Whether the file of `row` still holds what sync put there: an unwritten row's file may hold
/// what it held before, or nothing after a power cut, and neither is an edit of the person's.
fn left_by_sync(row: &FileRow, now: &[u8]) -> bool {
    let held = sha(now);
    held == row.body_hash || (!row.written && (now.is_empty() || Some(held) == row.replaces_hash))
}

impl Run<'_> {
    /// A teammate's delete moves the file into the archive. An edit of this computer's outlives
    /// it, and goes out again as a new file.
    fn delete(&mut self, file: Id) -> Result<(), FolderError> {
        let Some(row) = self.rows.remove(&file) else {
            return Ok(());
        };
        let rel = in_vault(&self.shared, &row.path);
        match read(&self.vault.root.join(&rel))? {
            None => {}
            Some(now) if left_by_sync(&row, &now) => {
                archive(&self.vault.root, &rel, &self.vault.layout.archive)?;
            }
            Some(now) => self.record(new_id()?, &row.path, 0, &now, row.origin)?,
        }
        self.state.forget_file(self.log, file)?;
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

    /// Whether `path` is promised to another file than `file`.
    fn taken(&self, file: Id, path: &str) -> bool {
        self.names
            .get(&fold(path))
            .is_some_and(|held| *held != file)
    }

    /// Leaves `file` out of this pull. A row still unwritten is settled as the disk has it, or
    /// it would hold the cursor for good, and nothing of it is sent.
    fn leave(&mut self, file: Id, seq: u64, path: PathBuf, why: Why) -> Result<(), FolderError> {
        self.left_out.push(LeftOut { path, why });
        let Some(row) = self.rows.get(&file).filter(|row| !row.written) else {
            return Ok(());
        };
        match read(&self.vault.root.join(in_vault(&self.shared, &row.path)))? {
            Some(now) => self.record(file, &row.path, seq, &now, row.origin),
            None => Ok(self.state.forget_file(self.log, file)?),
        }
    }

    /// Where a put or a move of `file` goes, and what it leaves on disk.
    fn place(&mut self, file: Id, last: Last) -> Result<(), FolderError> {
        let row = self.rows.get(&file).cloned();
        let Ok(safe) = safe_path(&last.path) else {
            let why = Why::Excluded(Excluded::Outside);
            return self.leave(file, last.seq, PathBuf::from(&last.path), why);
        };
        if !safe.iter().all(|p| p.to_str().is_some_and(can_name)) {
            return self.leave(file, last.seq, safe, Why::CannotWrite);
        }
        let path = match &row {
            Some(row) if spells(&row.path, &last.path) => row.path.clone(),
            _ => (1..)
                .map(|n| numbered(&last.path, n))
                .find(|p| !self.taken(file, p))
                .unwrap_or_else(|| last.path.clone()),
        };
        let rel = in_vault(&self.shared, &path);
        let old = row.as_ref().filter(|row| row.path != path);
        // A move with no new text carries the text of the file it moves.
        let body = match (&last.body, &row) {
            (Some(body), _) => body.clone(),
            (None, Some(row)) => match &row.body {
                Some(body) => body.clone(),
                None => return Ok(()),
            },
            (None, None) => return Ok(()),
        };
        if let Some(why) = excluded(self.vault, &self.here.save, &rel, &body) {
            return self.leave(file, last.seq, path.into(), Why::Excluded(why));
        }
        if let Some(old) = old {
            self.move_away(old, &rel)?;
        }

        let new_hash = sha(&body);
        let now = read(&self.vault.root.join(&rel))?;
        let origin = match (&row, &now) {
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
                        || (!row.written && Some(sha(now)) == row.replaces_hash)
                })
        };
        let edited = now.as_deref().filter(|now| !ours(now));
        let merged = match (edited, &row, &last.body) {
            (Some(now), Some(row), Some(_)) if old.is_none() => merged(row, &body, now),
            _ => None,
        };
        if let (Some(now), None) = (edited, &merged) {
            self.keep_copy(file, &path, now, last.at_ms, origin)?;
        }
        self.names.insert(fold(&path), file);
        let intent = Intent {
            file,
            path,
            version: last.seq,
            body_hash: new_hash,
            // A merge is the person's edit on top of this version, so nothing it replaces is
            // sync's: a death before it is marked leaves a conflict copy, never a lost edit.
            replaces_hash: if merged.is_some() {
                None
            } else {
                now.as_deref().map(sha)
            },
            body: Some(body),
            origin,
        };
        if merged.is_none() && now.as_deref().map(sha) == Some(new_hash) {
            self.settled.push(intent);
        } else {
            let merged = merged.zip(now.as_deref().map(sha));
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
        match read(&self.vault.root.join(&from))? {
            Some(now) if left_by_sync(row, &now) => {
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
            Some(now) => self.record(new_id()?, &row.path, 0, &now, row.origin)?,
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
        origin: Origin,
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
        self.record(new_id()?, &copy, 0, now, origin)?;
        self.conflicts.push(Conflict {
            file,
            kept: path.into(),
            copy: copy.into(),
        });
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

        let checks: Vec<_> = self
            .writes
            .iter()
            .map(|w| {
                let before = match &w.merged {
                    Some((_, edit)) => Some(*edit),
                    None => w.intent.replaces_hash,
                };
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
                    Some((bytes, _)) => bytes,
                    None => w.intent.body.as_deref().unwrap_or_default(),
                },
            })
            .collect();
        let results = replace_unchanged_batch(&self.vault.root, &batch, Privacy::Normal);

        let mut done: Vec<Id> = self.settled.iter().map(|i| i.file).collect();
        let mut refused = false;
        for (write, result) in self.writes.iter().zip(results) {
            match result {
                Ok(()) => done.push(write.intent.file),
                Err(_) => refused = true,
            }
        }
        self.state
            .written(self.log, &done, (!refused).then_some(cursor))?;
        Ok(Arrived {
            conflicts: self.conflicts,
            left_out: self.left_out,
        })
    }
}
