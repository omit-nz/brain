//! Takes what a person took back out of the copies and archived stores kept beside the live ones,
//! after the live change commits. Each is changed through a plain connection, never migrated or
//! switched to WAL, with deleted rows zeroed; live stores are never touched.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Context;
use brain_platform::fs::is_folder;
use rusqlite::{Connection, ErrorCode};
use uuid::Uuid;

use crate::db::{self, PlainTarget};
use crate::files;
use crate::fold::{self, of_the_file};
use crate::store::{self, Store};

/// A removal that could not change everything: the first failure, after the rest was done, and
/// what the person is told of the kept files it did reach.
#[derive(Debug)]
pub struct ScrubError {
    pub error: anyhow::Error,
    pub warnings: Vec<String>,
}

impl fmt::Display for ScrubError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:#}", self.error)
    }
}

impl std::error::Error for ScrubError {}

/// What a scrub did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ScrubOutcome {
    /// Rows changed, over every target.
    pub changed: usize,
    /// Kept files SQLite cannot read, or cannot rebuild: each may still hold what was to go.
    pub skipped_unreadable: usize,
    /// What the person is told of each, one line apiece.
    pub warnings: Vec<String>,
}

/// What the person is to be told of the removal `done`, one that failed elsewhere too.
pub fn warnings(done: &anyhow::Result<ScrubOutcome>) -> &[String] {
    match done {
        Ok(done) => &done.warnings,
        Err(e) => e.downcast_ref::<ScrubError>().map_or(&[], |e| &e.warnings),
    }
}

/// Leaves each warning of `done` in a notice of the record `schema` of `conn`, since a removal
/// the daemon or an assistant makes has no terminal to say it on, and hands `done` back. A removal
/// whose notice cannot be left fails, but one that had failed keeps its own error.
pub fn tell(
    done: anyhow::Result<ScrubOutcome>,
    conn: &Connection,
    schema: &str,
) -> anyhow::Result<ScrubOutcome> {
    let told = say(conn, schema, warnings(&done));
    after_telling(done, told)
}

/// [`tell`], for a caller with no connection to the record in `data`, which is opened only when
/// there is something to tell: a purge runs before there is a record.
pub fn tell_in(data: &Path, done: anyhow::Result<ScrubOutcome>) -> anyhow::Result<ScrubOutcome> {
    if warnings(&done).is_empty() {
        return done;
    }
    let told = Store::open(data).and_then(|store| say(&store.conn, "main", warnings(&done)));
    after_telling(done, told)
}

fn say(conn: &Connection, schema: &str, warnings: &[String]) -> anyhow::Result<()> {
    for warning in warnings {
        fold::say(conn, schema, store::UNSCRUBBED, warning)?;
    }
    Ok(())
}

fn after_telling(
    done: anyhow::Result<ScrubOutcome>,
    told: anyhow::Result<()>,
) -> anyhow::Result<ScrubOutcome> {
    match (done, told) {
        (Err(removal), Err(notice)) => {
            eprintln!("brain: no notice could be left of a kept file: {notice:#}");
            Err(removal)
        }
        (done, told) => told.and(done),
    }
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
            .any(|file| name.starts_with(&format!("{file}{}", files::UNREADABLE)));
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
/// cannot read is deleted where brain makes copies; where brain keeps it, it is said, as is a
/// damaged one no rebuild mends. A target that fails otherwise, locked or not writable, does not
/// stop the rest: the first such failure is the `ScrubError` returned once they are done, with
/// what is to be said of them.
pub fn in_every_target(
    data: &Path,
    mut work: impl FnMut(&Connection) -> rusqlite::Result<usize>,
) -> anyhow::Result<ScrubOutcome> {
    let mut outcome = ScrubOutcome::default();
    let mut failed = None;
    for (path, deletable) in walk_sqlite_targets(data) {
        match scrub(&path, &mut work) {
            Ok((changed, whole)) => {
                outcome.changed += changed;
                if whole {
                    continue;
                }
                if deletable {
                    if let Err(e) = db::clear(&path) {
                        failed.get_or_insert(e);
                    }
                    continue;
                }
                let shown = path.strip_prefix(data).unwrap_or(&path);
                let shown = shown.display().to_string().replace(['\r', '\n'], "");
                let warning = format!(
                    "brain could not take everything out of {shown} in its data folder, a file \
                     it keeps and cannot read whole. It may still hold what you have asked to \
                     have removed, now or later, until you delete it."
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
        Some(error) => Err(ScrubError {
            error,
            warnings: outcome.warnings,
        }
        .into()),
        None => Ok(outcome),
    }
}

/// The rows `work` changed in the target at `path`, and whether it reached every row there may
/// be: not where SQLite cannot read the file, or still faults it with its indexes rebuilt.
fn scrub(
    path: &Path,
    work: &mut impl FnMut(&Connection) -> rusqlite::Result<usize>,
) -> anyhow::Result<(usize, bool)> {
    let conn = match db::open_plain_for_scrub(path)? {
        PlainTarget::Skip => return Ok((0, true)),
        PlainTarget::InvalidHeader => return Ok((0, false)),
        PlainTarget::Open(conn) => conn,
    };
    let name = path.file_name().context("a target has a name")?;
    let name = name.to_string_lossy();
    // Set aside as unreadable, or kept as it was before a rebuild: an index of it may hide rows,
    // and a delete looks them up through it.
    if !name.contains(files::UNREADABLE) && !name.contains(files::BEFORE_REBUILD) {
        let changed = change(&conn, work)?;
        return Ok((changed.unwrap_or(0), changed.is_some()));
    }
    drop(conn);
    if let Some(done) = in_a_rebuilt_copy(path, work)? {
        return Ok(done);
    }
    // It cannot be rebuilt. What its indexes still find goes, and it is said all the same.
    Ok((change(&db::open_copy(path)?, work)?.unwrap_or(0), false))
}

/// `work` done in a rebuilt copy of the file at `path`, which takes its place only when there was
/// something to change, and whether SQLite then faults none of it. `None` when it cannot be
/// rebuilt or read.
fn in_a_rebuilt_copy(
    path: &Path,
    work: &mut impl FnMut(&Connection) -> rusqlite::Result<usize>,
) -> anyhow::Result<Option<(usize, bool)>> {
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
    if matches!(done, Ok(Some((n, _))) if n > 0) {
        db::put_in_place(&beside, path)?;
    } else {
        db::clear(&beside)?;
    }
    done
}

/// `work` on the copy at `path` once its indexes are rebuilt, since a delete looks rows up
/// through them, and whether SQLite then faults none of it: what a rebuild does not mend may
/// keep a row from the delete too.
fn in_a_rebuilt(
    path: &Path,
    work: &mut impl FnMut(&Connection) -> rusqlite::Result<usize>,
) -> anyhow::Result<Option<(usize, bool)>> {
    let PlainTarget::Open(conn) = db::open_plain_for_scrub(path)? else {
        return Ok(None);
    };
    match conn.execute_batch("REINDEX") {
        Ok(()) => {
            let changed = change(&conn, work)?;
            drop(conn);
            changed.map(|n| Ok((n, fold::faultless(path)?))).transpose()
        }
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
