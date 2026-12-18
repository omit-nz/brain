//! Takes what a person took back out of the copies and archived stores kept beside the live ones,
//! after the live change commits. Each is changed through a plain connection, never migrated or
//! switched to WAL, with deleted rows zeroed; live stores are never touched.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Context;
use brain_platform::fs::{is_folder, replace_file};
use rusqlite::{Connection, ErrorCode};
use uuid::Uuid;

use crate::db::{self, PlainTarget};
use crate::files;
use crate::fold::of_the_file;

/// A scrub that could not change every target: the first failure, after the rest were done.
#[derive(Debug)]
pub struct ScrubError(pub anyhow::Error);

impl fmt::Display for ScrubError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:#}", self.0)
    }
}

impl std::error::Error for ScrubError {}

/// What a scrub did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ScrubOutcome {
    /// Rows changed, over every target.
    pub changed: usize,
    /// Archived files SQLite cannot read, kept as they are.
    pub skipped_unreadable: usize,
    /// What the person is told of each, one line apiece.
    pub warnings: Vec<String>,
}

/// Every file in `data` a scrub changes, and whether it may be deleted when SQLite cannot read
/// it: the daily copies, migration copies and a half built `brain.db` are brain's own and are made
/// again, while a store set aside or archived is kept. No link is followed, and logs, markers and
/// temporary files are not targets.
pub fn walk_sqlite_targets(data: &Path) -> Vec<(PathBuf, bool)> {
    let mut found = Vec::new();
    for (path, name) in files_in(&data.join(files::BRAIN_COPIES)) {
        if name.ends_with(".db") {
            found.push((path, true));
        }
    }
    for (path, name) in files_in(data) {
        let set_aside = [files::BRAIN, files::VERDICTS]
            .iter()
            .chain(&files::TRUTH)
            .any(|file| name.starts_with(&format!("{file}.unreadable-")));
        let kept = set_aside
            || name.ends_with(".upgrading")
            || (name.starts_with("transcripts-set-aside-") && name.ends_with(".db"));
        // Copies, and what a cut run left half built: both are made again.
        let made_again = name.starts_with(&format!("{}.v", files::BRAIN))
            || name.starts_with(&files::building(files::BRAIN));
        if made_again {
            found.push((path, true));
        } else if kept {
            found.push((path, false));
        }
    }
    archived(&data.join(files::LEGACY_ARCHIVE), &mut found);
    found
}

/// Every file under the archive `dir`, however deep: it holds stores by any name. A link, at
/// any depth, is not a folder to go into.
fn archived(dir: &Path, found: &mut Vec<(PathBuf, bool)>) {
    if !is_folder(dir) {
        return;
    }
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        archived(&entry.path(), found);
    }
    found.extend(files_in(dir).into_iter().map(|(path, _)| (path, false)));
}

/// The plain files in the folder `dir` that could be a store, with their names; none when `dir`
/// is a link.
fn files_in(dir: &Path) -> Vec<(PathBuf, String)> {
    if !is_folder(dir) {
        return Vec::new();
    }
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| Some((e.path(), e.file_name().into_string().ok()?)))
        .filter(|(_, name)| {
            let log = ["-wal", "-shm", "-journal"]
                .iter()
                .any(|end| name.ends_with(end));
            // An archived marker may be numbered.
            let marker = name.ends_with(".made") || name.contains(".made.");
            !(log || marker || name.contains(".tmp."))
        })
        .collect()
}

/// Runs `work` on every target in `data`, which says how many rows it changed. A target SQLite
/// cannot read is deleted where brain makes copies, and kept and said where it keeps them. A
/// target that fails otherwise, locked or not writable, does not stop the rest: the first such
/// failure is the `ScrubError` returned once they are done.
pub fn in_every_target(
    data: &Path,
    mut work: impl FnMut(&Connection) -> rusqlite::Result<usize>,
) -> anyhow::Result<ScrubOutcome> {
    let mut outcome = ScrubOutcome::default();
    let mut failed = None;
    for (path, deletable) in walk_sqlite_targets(data) {
        match scrub(&path, &mut work) {
            Ok(Some(changed)) => outcome.changed += changed,
            Ok(None) if deletable => {
                if let Err(e) = db::clear(&path) {
                    failed.get_or_insert(e);
                }
            }
            Ok(None) => {
                let shown = path.display().to_string().replace(['\r', '\n'], "");
                let warning = format!(
                    "brain: could not scrub unreadable archived file {shown}; delete it once you no longer need it"
                );
                eprintln!("{warning}");
                outcome.skipped_unreadable += 1;
                outcome.warnings.push(warning);
            }
            Err(e) => {
                failed.get_or_insert(e.context(format!("scrubbing {}", path.display())));
            }
        }
    }
    match failed {
        Some(e) => Err(ScrubError(e).into()),
        None => Ok(outcome),
    }
}

/// The rows `work` changed in the target at `path`, or `None` when SQLite cannot read it.
fn scrub(
    path: &Path,
    work: &mut impl FnMut(&Connection) -> rusqlite::Result<usize>,
) -> anyhow::Result<Option<usize>> {
    let conn = match db::open_plain_for_scrub(path)? {
        PlainTarget::Skip => return Ok(Some(0)),
        PlainTarget::InvalidHeader => return Ok(None),
        PlainTarget::Open(conn) => conn,
    };
    let name = path.file_name().context("a target has a name")?;
    if !name.to_string_lossy().contains(files::BEFORE_REBUILD) {
        return change(&conn, work);
    }
    // Kept as it was before a rebuild, it still holds the index that hid rows, and a delete looks
    // them up through it. So the work is done in a rebuilt copy, which takes its place only when
    // there was something to delete.
    drop(conn);
    let mut beside = path.as_os_str().to_owned();
    beside.push(format!(".tmp.scrub.{}", std::process::id()));
    let beside = PathBuf::from(beside);
    match db::copy_pages(path, &beside) {
        Ok(()) => {}
        // Gone bad since it was kept: said, like any other that cannot be read.
        Err(e) if e.downcast_ref().is_some_and(of_the_file) => return Ok(None),
        Err(e) => return Err(e),
    }
    let done = in_a_rebuilt(&beside, work);
    if matches!(done, Ok(Some(n)) if n > 0) {
        // A log left beside either name would be read as the new file's own.
        db::remove_logs(&beside)?;
        db::remove_logs(path)?;
        replace_file(&beside, path)?;
    } else {
        db::clear(&beside)?;
    }
    done
}

/// `work` on the copy at `path` once its indexes are rebuilt, or `None` when no rebuild mends
/// it: a delete looks rows up through them.
fn in_a_rebuilt(
    path: &Path,
    work: &mut impl FnMut(&Connection) -> rusqlite::Result<usize>,
) -> anyhow::Result<Option<usize>> {
    let PlainTarget::Open(conn) = db::open_plain_for_scrub(path)? else {
        return Ok(None);
    };
    match conn.execute_batch("REINDEX") {
        Ok(()) => change(&conn, work),
        Err(e) if of_the_file(&e) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// The rows `work` changed through `conn`, or `None` when SQLite cannot read them.
fn change(
    conn: &Connection,
    work: &mut impl FnMut(&Connection) -> rusqlite::Result<usize>,
) -> anyhow::Result<Option<usize>> {
    // A change to a WAL store lands in its log until a checkpoint writes it back over the old
    // page, so the words leave the file only then; SQLite does nothing here in rollback mode.
    let changed = work(conn).and_then(|n| {
        if n > 0 {
            conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        }
        Ok(n)
    });
    match changed {
        Err(e)
            if matches!(
                e.sqlite_error_code(),
                Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)
            ) =>
        {
            Ok(None)
        }
        changed => Ok(Some(changed?)),
    }
}

/// Deletes the confirmed words of `note_ids` from every target in `data`.
pub fn confirmed_words(data: &Path, note_ids: &[Uuid]) -> anyhow::Result<ScrubOutcome> {
    in_every_target(data, |conn| {
        if !db::has_table(conn, "confirmed_words")? {
            return Ok(0);
        }
        let mut delete = conn.prepare("DELETE FROM confirmed_words WHERE note = ?1")?;
        note_ids
            .iter()
            .map(|id| delete.execute([id.to_string()]))
            .sum()
    })
}
