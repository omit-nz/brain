//! A shared folder on disk: what changed in it, and what arrives into it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use brain_wire::Id;

use crate::log::Local;

mod apply;
mod exclude;
mod local;
mod names;

pub use apply::apply;
pub use exclude::{excluded, safe_path};
pub use local::local_changes;

/// Why a folder could not be read or written.
#[derive(Debug, thiserror::Error)]
pub enum FolderError {
    /// The folder is not there (an unmounted disk, a renamed folder), or was emptied of its notes:
    /// nothing is written into it or sent for it.
    #[error("the folder is away, or was found empty")]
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

/// What the index says of a text at a path, before it is sent. It is sent only where this is
/// `Clear` both when its file is read and right before its commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Judged {
    /// It was read, and nothing holds it back.
    Clear,
    /// A filter holds it back.
    Held,
    /// No index pass has read it yet, or it could not be asked.
    NotYet,
}

/// Asks the index of a text, by the path it has relative to the vault and the hash of the very
/// bytes that would be sent. It is never read from the file again, which may hold another by then,
/// so the question before a commit is the same one.
pub type Judge<'a> = &'a dyn Fn(&Path, [u8; 32]) -> Judged;

/// A `Judge` that whoever runs the passes owns.
pub type OwnedJudge = Box<dyn Fn(&Path, [u8; 32]) -> Judged + Send + Sync>;

/// Why a pass left a file alone, for status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    Excluded(Excluded),
    /// A filter holds it back, by the index or by the text itself.
    Held,
    /// The index has not read it yet. It is sent by a pass after one of the index.
    NotRead,
    /// It cannot be looked at or read.
    Unreadable,
    /// This system cannot write a file of that name.
    CannotWrite,
}

/// A file a pass neither sent nor wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftOut {
    /// Relative to the folder. A path from a teammate that `safe_path` refuses is as it was sent,
    /// its control characters replaced, and left out as `Excluded::Outside`.
    pub path: PathBuf,
    pub why: Why,
}

/// What `local_changes` found: what to send, and what it will not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changed {
    pub changes: Vec<Local>,
    pub left_out: Vec<LeftOut>,
    /// By the file of each put and move of `changes`, what the judge cleared it by: its path in
    /// the vault as the disk spelled it then, and the hash of its bytes.
    pub asked: HashMap<Id, (PathBuf, [u8; 32])>,
}

/// What `apply` did beyond writing: the copies it made, and what it would not write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arrived {
    pub conflicts: Vec<Conflict>,
    pub left_out: Vec<LeftOut>,
}
