//! Takes what a person took back out of the copies and archived stores kept beside the live ones,
//! after the live change commits. Each is changed through a plain connection, never migrated or
//! switched to WAL, with deleted rows zeroed; live stores are never touched.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use anyhow::{Context, ensure};
use brain_platform::fs::is_folder;
use rusqlite::{Connection, ErrorCode, Transaction, TransactionBehavior};
use uuid::Uuid;

use crate::db::{self, PlainTarget};
use crate::files;
use crate::fold::{self, of_the_file, unless_faulted};
use crate::store::{self, Store};

/// A removal that could not change everything: the first failure, after the rest was done, and
/// what the person is told of each file it could not take everything out of.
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

pub(crate) fn say(conn: &Connection, schema: &str, warnings: &[String]) -> anyhow::Result<()> {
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
    let copies = data.join(files::BRAIN_COPIES);
    unlisted(&copies, &mut found);
    for (path, name) in files_in(&copies) {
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
    unlisted(dir, found);
    if !is_folder(dir) {
        return;
    }
    // By what the listing says of each, which needs no leave to look into `dir`.
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            archived(&entry.path(), found);
        }
    }
    found.extend(files_in(dir).into_iter().map(|(path, _)| (path, false)));
}

/// A folder that cannot be listed, or looked at, is a target itself, so opening it fails and it
/// is named rather than taken for empty.
fn unlisted(dir: &Path, found: &mut Vec<(PathBuf, bool)>) {
    let lost = if is_folder(dir) {
        fs::read_dir(dir).is_err()
    } else {
        fs::symlink_metadata(dir).is_err_and(|e| e.kind() != io::ErrorKind::NotFound)
    };
    if lost {
        found.push((dir.to_path_buf(), false));
    }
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

/// Fails for a folder among the targets, which is one that could not be listed or looked at.
fn listed(path: &Path) -> anyhow::Result<()> {
    if let Err(e) = fs::symlink_metadata(path)
        && e.kind() != io::ErrorKind::NotFound
    {
        return Err(e.into());
    }
    if is_folder(path) {
        fs::read_dir(path)?;
    }
    Ok(())
}

/// Runs `work` on every target in `data` that SQLite can read, opened only to read: nothing is
/// changed, held or said. A target SQLite cannot read is passed over, as a scrub says it. One
/// that fails otherwise does not stop the rest, and the first such failure is returned once they
/// are done. An index of a kept target may be out of step with its rows, so `work` reads none.
pub fn read_every_target(
    data: &Path,
    mut work: impl FnMut(&Connection) -> rusqlite::Result<()>,
) -> anyhow::Result<()> {
    let mut failed = None;
    for (path, _) in walk_sqlite_targets(data) {
        let read = listed(&path)
            .and_then(|()| db::open_read_only(&path))
            .and_then(|conn| match conn {
                Some(conn) => Ok(readable(work(&conn))?),
                None => Ok(None),
            });
        if let Err(e) = read {
            failed.get_or_insert(e.context(format!("reading {}", path.display())));
        }
    }
    failed.map_or(Ok(()), Err)
}

/// Runs `work` on every target in `data`, which says how many rows it changed and begins no
/// transaction of its own, since it may be inside one. A target SQLite cannot read is deleted
/// where brain makes copies; where brain keeps it, it is said, as is a damaged one no rebuild
/// mends. A target that fails otherwise, held or not writable, is said too and does not stop the
/// rest: the first such failure is the `ScrubError` returned once they are done.
pub fn in_every_target(
    data: &Path,
    mut work: impl FnMut(&Connection) -> rusqlite::Result<usize>,
) -> anyhow::Result<ScrubOutcome> {
    let mut outcome = ScrubOutcome::default();
    let mut failed = None;
    for (path, deletable) in walk_sqlite_targets(data) {
        let reached = listed(&path)
            .and_then(|()| scrub(&path, deletable, &mut work))
            .and_then(|(changed, whole)| {
                outcome.changed += changed;
                if !whole && deletable {
                    db::clear(&path)?;
                }
                Ok(whole || deletable)
            });
        let why = match reached {
            Ok(true) => continue,
            Ok(false) => {
                outcome.skipped_unreadable += 1;
                "a file it keeps and cannot read whole. It may still hold what you have asked to \
                 have removed, now or later. brain leaves it there, since it may be the only copy \
                 of what else it holds."
            }
            Err(e) => {
                failed.get_or_insert(e.context(format!("scrubbing {}", path.display())));
                "which brain could not change. It may still hold what you have asked to have \
                 removed, now or later; it is named once."
            }
        };
        let shown = path.strip_prefix(data).unwrap_or(&path);
        let shown = shown.display().to_string().replace(['\r', '\n'], "");
        let warning =
            format!("brain could not take everything out of {shown} in its data folder, {why}");
        eprintln!("{warning}");
        outcome.warnings.push(warning);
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

/// A change to a WAL store lands in its log, and the old page stays in the file until the log is
/// written back. An earlier run may have committed and got no further, so every target is
/// checkpointed, changed or not.
const LOG_KEPT: &str = "another connection keeps its log, so what was taken out may still be in it";

/// The rows `work` changed in the target at `path`, and whether it reached every row there may
/// be: not where SQLite cannot read the file, or still faults it with its indexes rebuilt. A file
/// brain makes again, `deletable`, is its own copy of a whole file; every other was kept as it
/// was found.
fn scrub(
    path: &Path,
    deletable: bool,
    work: &mut impl FnMut(&Connection) -> rusqlite::Result<usize>,
) -> anyhow::Result<(usize, bool)> {
    let conn = match db::open_plain_for_scrub(path)? {
        PlainTarget::Skip => return Ok((0, true)),
        PlainTarget::InvalidHeader => return Ok((0, false)),
        PlainTarget::Open(conn) => conn,
    };
    let name = path.file_name().context("a target has a name")?;
    let name = name.to_string_lossy();
    // Kept as it was found, an earlier release's daily copy, a file set aside as unreadable or
    // one kept from before a rebuild: an index of it may hide rows, and a delete looks them up
    // through it. Nothing checked it when it was kept.
    if deletable && !name.contains(files::UNREADABLE) && !name.contains(files::BEFORE_REBUILD) {
        let changed = change(&conn, work)?;
        return Ok((changed.unwrap_or(0), changed.is_some()));
    }
    if let Some(done) = change_rebuilt(&conn, work)? {
        return Ok(done);
    }
    // It cannot be rebuilt. What its indexes still find goes, and it is said all the same.
    Ok((change(&conn, work)?.unwrap_or(0), false))
}

/// `work` on the file behind `conn` once its indexes are rebuilt, and whether SQLite then faults
/// none of it: what a rebuild does not mend may keep a row from the delete too. `None` when it
/// cannot be rebuilt or read. It is one transaction on the file itself, kept only when there was
/// something to take out. One brain may not write fails here even with nothing to take out: with
/// no rebuild, nothing says an index of it does not hide a row. No rebuilt copy takes the file's
/// place: Windows replaces no file that another holds open, and elsewhere the holder would go on
/// with one that is gone.
fn change_rebuilt(
    conn: &Connection,
    work: &mut impl FnMut(&Connection) -> rusqlite::Result<usize>,
) -> anyhow::Result<Option<(usize, bool)>> {
    let rebuilt = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)
        .and_then(|tx| tx.execute_batch("REINDEX").map(|()| tx));
    let tx = match rebuilt {
        Ok(tx) => tx,
        Err(e) if of_the_file(&e) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let Some(changed) = readable(work(&tx))? else {
        return Ok(None);
    };
    let check = tx.query_row("PRAGMA integrity_check", [], db::first_text);
    let whole = unless_faulted(check.map(|said| said == "ok").map_err(Into::into))?;
    if changed > 0 {
        tx.commit()?;
    } else {
        tx.rollback()?;
    }
    ensure!(db::clear_log(conn)?, LOG_KEPT);
    Ok(Some((changed, whole)))
}

/// The rows `work` changed through `conn`, or `None` when SQLite cannot read them.
fn change(
    conn: &Connection,
    work: &mut impl FnMut(&Connection) -> rusqlite::Result<usize>,
) -> anyhow::Result<Option<usize>> {
    let done = work(conn).and_then(|n| Ok((n, db::clear_log(conn)?)));
    let Some((changed, cleared)) = readable(done)? else {
        return Ok(None);
    };
    ensure!(cleared, LOG_KEPT);
    Ok(Some(changed))
}

/// `done`, or `None` when SQLite cannot read what was asked of the file.
fn readable<T>(done: rusqlite::Result<T>) -> anyhow::Result<Option<T>> {
    match done {
        Err(e)
            if matches!(
                e.sqlite_error_code(),
                Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)
            ) =>
        {
            Ok(None)
        }
        done => Ok(Some(done?)),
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
