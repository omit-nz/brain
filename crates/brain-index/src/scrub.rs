//! Takes what a person took back out of the copies and archived stores kept beside the live ones,
//! after the live change commits. Each is changed through a plain connection, never migrated or
//! switched to WAL, with deleted rows zeroed; live stores are never touched.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use anyhow::{Context, ensure};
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
    walk(data)
        .into_iter()
        .filter_map(|(path, found)| Some((path, found.ok()?)))
        .collect()
}

/// What `walk_sqlite_targets` gives, and each folder that could not be looked at or listed to its
/// end, with why: it is named rather than taken for empty.
type Walked = Vec<(PathBuf, io::Result<bool>)>;

fn walk(data: &Path) -> Walked {
    let mut walked = Walked::new();
    let copies = stores(listing(&data.join(files::BRAIN_COPIES), &mut walked));
    for (path, name) in copies {
        if name.ends_with(".db") {
            walked.push((path, Ok(true)));
        }
    }
    for (path, name) in stores(listing(data, &mut walked)) {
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
            walked.push((path, Ok(true)));
        } else if kept {
            walked.push((path, Ok(false)));
        }
    }
    archived(&data.join(files::LEGACY_ARCHIVE), &mut walked);
    walked
}

/// Every file under the archive `dir`, however deep: it holds stores by any name. A link, at
/// any depth, is not a folder to go into.
fn archived(dir: &Path, walked: &mut Walked) {
    let entries = listing(dir, walked);
    for (path, kind) in &entries {
        if kind.is_dir() {
            archived(path, walked);
        }
    }
    walked.extend(stores(entries).map(|(path, _)| (path, Ok(false))));
}

/// The entries of the folder `dir`, each with what it is; none when there is no such folder, or
/// it is a link. One that cannot be listed to its end is in `walked` too.
fn listing(dir: &Path, walked: &mut Walked) -> Vec<(PathBuf, fs::FileType)> {
    let mut entries = Vec::new();
    let mut read = || -> io::Result<()> {
        if !fs::symlink_metadata(dir)?.is_dir() {
            return Ok(());
        }
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            match entry.file_type() {
                Ok(kind) => entries.push((entry.path(), kind)),
                // Gone since it was listed.
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    };
    if let Err(e) = read()
        && e.kind() != io::ErrorKind::NotFound
    {
        walked.push((dir.to_path_buf(), Err(e)));
    }
    entries
}

/// The plain files among `entries` that could be a store, with their names.
fn stores(entries: Vec<(PathBuf, fs::FileType)>) -> impl Iterator<Item = (PathBuf, String)> {
    entries
        .into_iter()
        .filter(|(_, kind)| kind.is_file())
        .filter_map(|(path, _)| {
            let name = path.file_name()?.to_str()?.to_string();
            Some((path, name))
        })
        .filter(|(_, name)| {
            let log = ["-wal", "-shm", "-journal"]
                .iter()
                .any(|end| name.ends_with(end));
            // An archived marker may be numbered.
            let marker = name.ends_with(".made") || name.contains(".made.");
            !(log || marker || name.contains(".tmp."))
        })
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
    for (path, found) in walk(data) {
        let read = found
            .map_err(anyhow::Error::from)
            .and_then(|_| db::open_read_only(&path))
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

/// Whether `held` answers yes for any target in `data`, opened only to read. Unlike
/// `read_every_target`, what cannot be listed or read is an error: it has not answered.
pub(crate) fn any_target(
    data: &Path,
    mut held: impl FnMut(&Connection) -> rusqlite::Result<bool>,
) -> anyhow::Result<bool> {
    for (path, found) in walk(data) {
        found.with_context(|| format!("looking at {}", path.display()))?;
        if let Some(conn) = db::open_read_only(&path)?
            && held(&conn)?
        {
            return Ok(true);
        }
    }
    Ok(false)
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
    for (path, found) in walk(data) {
        let reached = found.map_err(anyhow::Error::from).and_then(|deletable| {
            let (changed, whole) = scrub(&path, deletable, &mut work)?;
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
        let mut shown = shown.display().to_string().replace(['\r', '\n'], "");
        if shown.is_empty() {
            shown = ".".into();
        }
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
