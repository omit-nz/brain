//! A shared folder on disk: what changed in it, and what arrives into it.

use std::path::{Path, PathBuf};

use brain_note::Vault;
use brain_wire::{Id, Refused};

use crate::log::{Local, Pulled};
use crate::state::State;

/// Why a folder could not be read or written.
#[derive(Debug, thiserror::Error)]
pub enum FolderError {
    /// The folder is not there (an unmounted disk, a renamed folder): nothing is sent for it.
    #[error("the folder is away")]
    Away,
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    State(#[from] anyhow::Error),
}

/// A teammate's version kept beside the one the person edited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub file: Id,
    /// The file that kept its name, relative to the folder.
    pub kept: PathBuf,
    /// The copy, `Note (conflict, <computer>, <YYYY-MM-DD HHMM>).md`.
    pub copy: PathBuf,
}

/// Why a file is never synced, in either direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Excluded {
    Outside,
    Hidden,
    Underscore,
    Link,
    SaveFolder,
    Inbox,
    Private,
    VisibilityPrivate,
    Memory,
    Archive,
    HoldsSecret,
    TooLarge,
}

/// What a pass over a folder knows that no log holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Here {
    /// The save folder, relative to the vault, which `excluded` never lets through.
    pub save: PathBuf,
    /// This computer's name, for a conflict copy. The caller takes it from the folder's members.
    pub computer: String,
}

/// Why a pass left a file alone, for status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    Excluded(Excluded),
    /// It cannot be looked at or read.
    Unreadable,
    /// This system cannot write a file of that name.
    CannotWrite,
}

/// A file a pass neither sent nor wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftOut {
    /// Relative to the folder. A path from a teammate that `safe_path` refuses is as it was sent,
    /// left out as `Excluded::Outside`.
    pub path: PathBuf,
    pub why: Why,
}

/// What `local_changes` found: what to send, and what it will not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changed {
    pub changes: Vec<Local>,
    pub left_out: Vec<LeftOut>,
}

/// What `apply` did beyond writing: the copies it made, and what it would not write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arrived {
    pub conflicts: Vec<Conflict>,
    pub left_out: Vec<LeftOut>,
}

/// What changed in `folder` since sync last wrote it: new, edited, moved and deleted files, and
/// which files it leaves out.
pub fn local_changes(
    state: &State,
    vault: &Vault,
    folder: &Path,
    here: &Here,
) -> Result<Changed, FolderError> {
    let _ = (state, vault, folder, here);
    todo!("Task 8")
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
    let _ = (state, vault, folder, log, pulled, here);
    todo!("Task 8")
}

/// A path from a teammate: relative, normal components only, ends `.md`, no control characters.
pub fn safe_path(path: &str) -> Result<PathBuf, Refused> {
    let _ = path;
    todo!("Task 8")
}

/// The one rule of what is never synced, used on what is sent and on what arrives. The save
/// folder is config, so it is passed in. It refuses whatever the vault walk skips.
pub fn excluded(vault: &Vault, save: &Path, rel: &Path, body: &[u8]) -> Option<Excluded> {
    let _ = (vault, save, rel, body);
    todo!("Task 8")
}
