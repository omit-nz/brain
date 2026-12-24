//! Takes what a person took back out of the copies and archived stores kept beside the live ones,
//! after the live change commits. Each is changed through a plain connection, never migrated or
//! switched to WAL, with deleted rows zeroed; live stores are never touched.

use std::fmt;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, ensure};
use brain_platform::fs::is_link;
use rusqlite::{Connection, ErrorCode};
use uuid::Uuid;

use crate::db::{self, LOGS, PlainTarget};
use crate::files;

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
    /// Those of them that may hold what was to be taken out.
    pub unread: Vec<PathBuf>,
}

pub(crate) const REMOVE: &str =
    "Remove that file, and any beside it named the same with -wal, -shm or -journal";

impl ScrubOutcome {
    /// Fails when a file that could not be read may still hold what was to be taken out: any but
    /// one brain names for a record in `never_held`, which did not keep such a thing.
    pub fn all_read(&self, never_held: &[&str]) -> anyhow::Result<()> {
        let unread: Vec<String> = self
            .unread
            .iter()
            .filter(|path| !named_as(path, never_held))
            .map(|path| {
                let path = path.display();
                format!("{path} cannot be read and may still hold what was deleted. {REMOVE}")
            })
            .collect();
        ensure!(unread.is_empty(), unread.join("; "));
        Ok(())
    }
}

/// How the names of past sessions' stores begin: `transcripts.db`, and those `reset` set aside.
pub(crate) const SESSIONS: &str = "transcripts";

/// How the names brain gives the stores and copies of each record begin.
const RECORDS: [&str; 11] = [
    SESSIONS,
    files::BRAIN,
    files::BRAIN_COPIES,
    files::STORE,
    files::COPIES,
    files::HOURS,
    files::HOURS_COPIES,
    files::ACTIVITY,
    files::VERDICTS,
    files::INDEX_2,
    files::OLD_INDEX,
];

/// A place that may hold a store and was not looked into, with why.
type Missed = (PathBuf, anyhow::Error);

/// Every file in `data` a scrub changes, and whether it may be deleted when SQLite cannot read
/// it: the daily copies, migration copies and a half built `brain.db` are brain's own and are made
/// again, while a store set aside or archived is kept. No link is followed, and logs, markers and
/// temporary files are not targets.
pub fn walk_sqlite_targets(data: &Path) -> Vec<(PathBuf, bool)> {
    walk(data, &mut Vec::new())
}

/// `walk_sqlite_targets` over what may hold what `record`'s stores do: not a file, or in a
/// folder, that brain names for another record.
fn walk_of(data: &Path, record: &str, missed: &mut Vec<Missed>) -> Vec<(PathBuf, bool)> {
    let others: Vec<&str> = RECORDS
        .into_iter()
        .filter(|other| *other != record)
        .collect();
    let may_hold = |path: &Path| named_for_none(data, path, &others);
    let mut found = walk(data, missed);
    found.retain(|(path, _)| may_hold(path));
    missed.retain(|(path, _)| may_hold(path));
    found
}

/// Whether `path`, in `data`, is neither a file nor in a folder that brain names for one of
/// `records`.
fn named_for_none(data: &Path, path: &Path, records: &[&str]) -> bool {
    path.strip_prefix(data).unwrap_or(path).iter().all(|part| {
        let part = part.to_string_lossy();
        !records.iter().any(|record| part.starts_with(record))
    })
}

/// The targets a scrub of past sessions changes, by whatever name. A place that was not looked
/// into is the error, since a store may be in it.
pub(crate) fn kept_sessions(data: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let mut missed = Vec::new();
    let found = walk_of(data, SESSIONS, &mut missed);
    if !missed.is_empty() {
        return Err(all_of(missed.into_iter().map(|(_, why)| why)));
    }
    Ok(found.into_iter().map(|(path, _)| path).collect())
}

/// Whether `path`, or the folder it is in, is named for one of `records`.
fn named_as(path: &Path, records: &[&str]) -> bool {
    [Some(path), path.parent()]
        .into_iter()
        .filter_map(|path| path?.file_name())
        .any(|name| {
            let name = name.to_string_lossy();
            records.iter().any(|record| name.starts_with(record))
        })
}

/// Whether the file at `path`, which SQLite may not be able to read, may hold what a record kept:
/// a database, or one brain names for a record, with something in it or in a log of it.
pub(crate) fn may_hold_words(path: &Path) -> bool {
    let empty = |end| match fs::metadata(beside(path, end)) {
        Ok(found) => found.len() == 0,
        Err(e) => e.kind() == io::ErrorKind::NotFound,
    };
    // `-shm` holds no page.
    !["", "-wal", "-journal"].into_iter().all(empty)
        && (named_as(path, &RECORDS) || is_database(path))
}

pub(crate) fn named_for_sessions(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name.to_string_lossy().starts_with(SESSIONS))
}

/// Every one of `failed`, each with its cause.
fn all_of(failed: impl Iterator<Item = anyhow::Error>) -> anyhow::Error {
    let said: Vec<String> = failed.map(|e| format!("{e:#}")).collect();
    anyhow!(said.join("; "))
}

/// `walk_sqlite_targets`, with what was not looked into put in `missed`.
fn walk(data: &Path, missed: &mut Vec<Missed>) -> Vec<(PathBuf, bool)> {
    let mut found = Vec::new();
    // These hold copies of `brain.db` and nothing said.
    for (path, name, kind) in stores(&entries(&data.join(files::BRAIN_COPIES), missed)) {
        if name.ends_with(".db") {
            target(path, kind, true, &mut found, missed);
        }
    }
    for (path, name, kind) in stores(&entries(data, missed)) {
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
        if made_again || kept {
            target(path, kind, made_again, &mut found, missed);
        }
    }
    archived(&data.join(files::LEGACY_ARCHIVE), &mut found, missed);
    found
}

/// Every file under the archive `dir`, however deep: it holds stores by any name. A link, at
/// any depth, is not a folder to go into.
fn archived(dir: &Path, found: &mut Vec<(PathBuf, bool)>, missed: &mut Vec<Missed>) {
    let held = entries(dir, missed);
    for (path, kind) in &held {
        if kind.is_dir() {
            archived(path, found, missed);
        }
    }
    for (path, _, kind) in stores(&held) {
        target(path, kind, false, found, missed);
    }
}

/// Puts the store at `path` in `found`, or in `missed` when it or a log of it is a link.
fn target(
    path: PathBuf,
    kind: fs::FileType,
    deletable: bool,
    found: &mut Vec<(PathBuf, bool)>,
    missed: &mut Vec<Missed>,
) {
    let linked = kind.is_symlink().then(|| path.clone());
    let log = || {
        LOGS.iter()
            .map(|end| beside(&path, end))
            .find(|log| is_link(log))
    };
    match linked.or_else(log) {
        Some(link) => missed.push(not_followed(link)),
        None => found.push((path, deletable)),
    }
}

/// The name of `path` with `end` after it: where SQLite keeps a log of it.
fn beside(path: &Path, end: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(end);
    PathBuf::from(name)
}

fn not_followed(path: PathBuf) -> Missed {
    let why = anyhow!(
        "{} is a link, which brain does not follow (move what it points to into its place, or \
         remove the link if that holds no past sessions)",
        path.display()
    );
    (path, why)
}

/// What the folder `dir` holds. A link, or a failure to look, is put in `missed`, beside what was
/// listed before it.
fn entries(dir: &Path, missed: &mut Vec<Missed>) -> Vec<(PathBuf, fs::FileType)> {
    let mut found = Vec::new();
    if is_link(dir) {
        missed.push(not_followed(dir.to_path_buf()));
    } else if let Err(e) = list(dir, &mut found) {
        let said = format!("listing {} (make it readable)", dir.display());
        missed.push((dir.to_path_buf(), anyhow::Error::new(e).context(said)));
    }
    found
}

/// Puts in `found` what the folder `dir` holds: nothing when it is not there or is no folder.
fn list(dir: &Path, found: &mut Vec<(PathBuf, fs::FileType)>) -> io::Result<()> {
    match fs::symlink_metadata(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        looked => {
            if !looked?.is_dir() {
                return Ok(());
            }
        }
    }
    let entries = fs::read_dir(dir)?.map(|entry| {
        let entry = entry?;
        Ok((entry.path(), entry.file_type()?))
    });
    gather(entries, found)
}

fn gather(
    entries: impl Iterator<Item = io::Result<(PathBuf, fs::FileType)>>,
    found: &mut Vec<(PathBuf, fs::FileType)>,
) -> io::Result<()> {
    let mut failed = Ok(());
    for entry in entries {
        match entry {
            Ok(entry) => found.push(entry),
            // It went between its naming and the look at it.
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => failed = Err(e),
        }
    }
    failed
}

/// The files and links among `entries` that could be a store, with their names.
fn stores(
    entries: &[(PathBuf, fs::FileType)],
) -> impl Iterator<Item = (PathBuf, String, fs::FileType)> {
    entries
        .iter()
        .filter(|(_, kind)| kind.is_file() || kind.is_symlink())
        .filter_map(|(path, kind)| {
            let name = path.file_name()?.to_str()?.to_owned();
            Some((path.clone(), name, *kind))
        })
        .filter(|(_, name, _)| {
            let log = LOGS.iter().any(|end| name.ends_with(end));
            // An archived marker may be numbered.
            let marker = name.ends_with(".made") || name.contains(".made.");
            !(log || marker || name.contains(".tmp."))
        })
}

/// Runs `work`, which says how many rows it changed, on every target in `data` that holds one of
/// `tables`, those it removes from. A target SQLite cannot read is deleted where brain makes
/// copies, and kept and said where it keeps them. A target that fails otherwise, locked or not
/// writable, does not stop the rest: every such failure, and every place not looked into, is in
/// the `ScrubError` returned once they are done. Stores of past sessions and of traces hold
/// nothing taken back this way, so one that cannot be changed or looked into is no failure.
pub fn in_every_target(
    data: &Path,
    tables: &[&str],
    work: impl FnMut(&Connection) -> rusqlite::Result<usize>,
) -> anyhow::Result<ScrubOutcome> {
    let holds = |path: &Path| named_for_none(data, path, &[SESSIONS, files::VERDICTS]);
    let mut missed = Vec::new();
    let targets = walk(data, &mut missed);
    missed.retain(|(path, _)| holds(path));
    in_targets(targets, missed, tables, work, holds)
}

/// `in_every_target` over only what may hold what `record`'s stores do, so what is kept for
/// another record never keeps this one from being done.
pub fn in_targets_of(
    data: &Path,
    record: &str,
    tables: &[&str],
    work: impl FnMut(&Connection) -> rusqlite::Result<usize>,
) -> anyhow::Result<ScrubOutcome> {
    let mut missed = Vec::new();
    let targets = walk_of(data, record, &mut missed);
    in_targets(targets, missed, tables, work, |_| true)
}

fn in_targets(
    targets: Vec<(PathBuf, bool)>,
    missed: Vec<Missed>,
    tables: &[&str],
    mut work: impl FnMut(&Connection) -> rusqlite::Result<usize>,
    counts: impl Fn(&Path) -> bool,
) -> anyhow::Result<ScrubOutcome> {
    let mut outcome = ScrubOutcome::default();
    let mut failed: Vec<anyhow::Error> = missed.into_iter().map(|(_, why)| why).collect();
    for (path, deletable) in targets {
        let failure = match scrub(&path, tables, &mut work) {
            Ok(Some(changed)) => {
                outcome.changed += changed;
                continue;
            }
            Ok(None) if deletable => match db::clear(&path) {
                Ok(()) => continue,
                Err(e) => e,
            },
            Ok(None) => {
                let shown = path.display().to_string().replace(['\r', '\n'], "");
                let warning = format!(
                    "brain: could not scrub unreadable archived file {shown}; delete it once you no longer need it"
                );
                eprintln!("{warning}");
                if may_hold_words(&path) {
                    outcome.unread.push(path.clone());
                }
                outcome.skipped_unreadable += 1;
                outcome.warnings.push(warning);
                continue;
            }
            Err(e) => e,
        };
        if !counts(&path) {
            continue;
        }
        let step = if passing(&failure) {
            "clear what stopped it, named here"
        } else {
            "make it and its folder readable and writable, with nothing else holding it open"
        };
        let said = format!("scrubbing {} ({step})", path.display());
        failed.push(failure.context(said));
    }
    if failed.is_empty() {
        Ok(outcome)
    } else {
        Err(ScrubError(all_of(failed.into_iter())).into())
    }
}

/// Whether `error` came of the machine, not of the file or of who may change it.
pub(crate) fn passing(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause
            .downcast_ref::<rusqlite::Error>()
            .and_then(rusqlite::Error::sqlite_error_code)
            .is_some_and(|code| {
                matches!(
                    code,
                    ErrorCode::DiskFull
                        | ErrorCode::SystemIoFailure
                        | ErrorCode::OutOfMemory
                        | ErrorCode::OperationInterrupted
                )
            })
    })
}

/// The rows `work` changed in the target at `path`, or `None` when SQLite cannot read it.
fn scrub(
    path: &Path,
    tables: &[&str],
    work: &mut impl FnMut(&Connection) -> rusqlite::Result<usize>,
) -> anyhow::Result<Option<usize>> {
    let conn = match db::open_plain_for_scrub(path)? {
        PlainTarget::Skip => return Ok(Some(0)),
        PlainTarget::InvalidHeader => return Ok(None),
        PlainTarget::Open(conn) => conn,
    };
    let done = written_back(&conn, tables, work);
    match done {
        Err(e)
            if matches!(
                e.sqlite_error_code(),
                Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)
            ) =>
        {
            Ok(None)
        }
        done => {
            let (changed, busy) = done?;
            ensure!(
                !busy,
                "another program is reading it, so its log cannot be written back"
            );
            Ok(Some(changed))
        }
    }
}

/// `work` on a target that holds one of `tables`, then its log written back: the rows changed, and
/// whether a reader kept the log. A change to a WAL store lands in its log until a checkpoint
/// writes it back over the old page, so the words leave the file only then. That runs whether or
/// not this pass changed a row, since an earlier one may have been kept from it; SQLite does
/// nothing here in rollback mode.
fn written_back(
    conn: &Connection,
    tables: &[&str],
    work: &mut impl FnMut(&Connection) -> rusqlite::Result<usize>,
) -> rusqlite::Result<(usize, bool)> {
    for table in tables {
        if db::has_table(conn, table)? {
            let changed = work(conn)?;
            let busy = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
            return Ok((changed, busy));
        }
    }
    Ok((0, false))
}

/// Whether the file at `path` starts as a database does: one SQLite then cannot read is damaged.
fn is_database(path: &Path) -> bool {
    let mut head = [0; 16];
    let read = fs::File::open(path).and_then(|mut file| file.read_exact(&mut head));
    read.is_ok() && head == *b"SQLite format 3\0"
}

/// Deletes the confirmed words of `note_ids` from every target in `data`.
pub fn confirmed_words(data: &Path, note_ids: &[Uuid]) -> anyhow::Result<ScrubOutcome> {
    in_every_target(data, &["confirmed_words"], |conn| {
        let mut delete = conn.prepare("DELETE FROM confirmed_words WHERE note = ?1")?;
        note_ids
            .iter()
            .map(|id| delete.execute([id.to_string()]))
            .sum()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file may go between its naming and the look at it, in a folder brain writes to.
    #[test]
    fn an_entry_that_does_not_read_hides_no_other() {
        let kind = fs::metadata(".").unwrap().file_type();
        let entry = |name: &str| Ok((PathBuf::from(name), kind));
        let failed = |what| Err(io::Error::from(what));
        let names = |found: &[(PathBuf, fs::FileType)]| {
            let names = found.iter().map(|(path, _)| path.display().to_string());
            names.collect::<Vec<_>>()
        };

        let mut found = Vec::new();
        let gone = [failed(io::ErrorKind::NotFound), entry("a")];
        gather(gone.into_iter(), &mut found).unwrap();
        assert_eq!(names(&found), ["a"]);

        let mut found = Vec::new();
        let shut = [failed(io::ErrorKind::PermissionDenied), entry("b")];
        let why = gather(shut.into_iter(), &mut found).unwrap_err();
        assert_eq!(why.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(names(&found), ["b"]);
    }
}
