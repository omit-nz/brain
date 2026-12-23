//! Takes what a person took back out of the copies and archived stores kept beside the live ones,
//! after the live change commits. Each is changed through a plain connection, never migrated or
//! switched to WAL, with deleted rows zeroed; live stores are never touched.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, ErrorCode};
use uuid::Uuid;

use crate::db::{self, PlainTarget};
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
}

/// Every file in `data` a scrub changes, and whether it may be deleted when SQLite cannot read
/// it: the daily copies, migration copies and a half built `brain.db` are brain's own and are made
/// again, while a store set aside or archived is kept. No link is followed, and logs, markers and
/// temporary files are not targets.
pub fn walk_sqlite_targets(data: &Path) -> Vec<(PathBuf, bool)> {
    walk(data, &mut None)
}

/// The targets that may hold what was said in past sessions, all of them named for
/// `transcripts.db`. A folder that cannot be listed is the error, since one may be in it.
pub(crate) fn kept_sessions(data: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let mut unlisted = None;
    let found = walk(data, &mut unlisted);
    if let Some(e) = unlisted {
        return Err(e);
    }
    Ok(found
        .into_iter()
        .map(|(path, _)| path)
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("transcripts"))
        })
        .collect())
}

/// `walk_sqlite_targets`, with the first failure to list a folder that may hold a store of past
/// sessions put in `unlisted`.
fn walk(data: &Path, unlisted: &mut Option<anyhow::Error>) -> Vec<(PathBuf, bool)> {
    let mut found = Vec::new();
    // These hold copies of `brain.db` and nothing said.
    for (path, name) in stores(&entries(&data.join(files::BRAIN_COPIES), &mut None)) {
        if name.ends_with(".db") {
            found.push((path, true));
        }
    }
    for (path, name) in stores(&entries(data, unlisted)) {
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
    archived(&data.join(files::LEGACY_ARCHIVE), &mut found, unlisted);
    found
}

/// Every file under the archive `dir`, however deep: it holds stores by any name. A link, at
/// any depth, is not a folder to go into.
fn archived(dir: &Path, found: &mut Vec<(PathBuf, bool)>, unlisted: &mut Option<anyhow::Error>) {
    let held = entries(dir, unlisted);
    for (path, kind) in &held {
        if kind.is_dir() {
            archived(path, found, unlisted);
        }
    }
    found.extend(stores(&held).map(|(path, _)| (path, false)));
}

/// What the folder `dir` holds. A failure to look is put in `unlisted`, beside what was listed
/// before it.
fn entries(dir: &Path, unlisted: &mut Option<anyhow::Error>) -> Vec<(PathBuf, fs::FileType)> {
    let mut found = Vec::new();
    if let Err(e) = list(dir, &mut found) {
        let said = format!("listing {}", dir.display());
        unlisted.get_or_insert(anyhow::Error::new(e).context(said));
    }
    found
}

/// Puts in `found` what the folder `dir` holds: nothing when it is not there or is a link.
fn list(dir: &Path, found: &mut Vec<(PathBuf, fs::FileType)>) -> io::Result<()> {
    match fs::symlink_metadata(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        looked => {
            if !looked?.is_dir() {
                return Ok(());
            }
        }
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        found.push((entry.path(), entry.file_type()?));
    }
    Ok(())
}

/// The plain files among `entries` that could be a store, with their names.
fn stores(entries: &[(PathBuf, fs::FileType)]) -> impl Iterator<Item = (PathBuf, String)> {
    entries
        .iter()
        .filter(|(_, kind)| kind.is_file())
        .filter_map(|(path, _)| Some((path.clone(), path.file_name()?.to_str()?.to_owned())))
        .filter(|(_, name)| {
            let log = ["-wal", "-shm", "-journal"]
                .iter()
                .any(|end| name.ends_with(end));
            // An archived marker may be numbered.
            let marker = name.ends_with(".made") || name.contains(".made.");
            !(log || marker || name.contains(".tmp."))
        })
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
    // A change to a WAL store lands in its log until a checkpoint writes it back over the old
    // page, so the words leave the file only then; SQLite does nothing here in rollback mode.
    let changed = work(&conn).and_then(|n| {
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
