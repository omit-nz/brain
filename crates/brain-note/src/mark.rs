//! `.brain`, the one file brain adds to a vault: the vault's id and whether brain made the folder.
//! An unreadable mark, or one a sync service merged, is never read as an absent one.

use std::fs;
use std::io;
use std::path::Path;

use brain_platform::fs::{Privacy, is_link, replace_unchanged, write_atomic};
use serde::Deserialize;
use uuid::Uuid;

pub const MARK: &str = ".brain";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mark {
    pub id: Uuid,
    pub made: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum MarkError {
    #[error("{0}")]
    Unreadable(String),
    #[error("it holds two ids or conflict markers, as a sync conflict leaves it")]
    Conflict,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    id: String,
    made: bool,
}

/// The mark at `root`; `None` only when there is no file.
pub fn read(root: &Path) -> Result<Option<Mark>, MarkError> {
    let path = root.join(MARK);
    if is_link(&path) {
        return Err(MarkError::Unreadable("it is a link".into()));
    }
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(MarkError::Unreadable(e.to_string())),
    };
    let unreadable = |why: &str| MarkError::Unreadable(why.into());
    let text = String::from_utf8(bytes).map_err(|_| unreadable("it is not UTF-8"))?;
    if conflicted(&text) {
        return Err(MarkError::Conflict);
    }
    let file: File = toml::from_str(&text).map_err(|e| unreadable(e.message()))?;
    let id = file
        .id
        .parse()
        .map_err(|_| unreadable("its id is not a UUID"))?;
    Ok(Some(Mark {
        id,
        made: file.made,
    }))
}

/// Conflict markers, or a key written twice: what a sync service leaves when it merges two marks.
fn conflicted(text: &str) -> bool {
    let marked = text.lines().any(|l| {
        ["<<<<<<<", "=======", ">>>>>>>"]
            .iter()
            .any(|m| l.starts_with(m))
    });
    let twice = ["id", "made"].iter().any(|key| {
        text.lines()
            .filter(|l| l.split_once('=').is_some_and(|(k, _)| k.trim() == *key))
            .count()
            > 1
    });
    marked || twice
}

pub fn write(root: &Path, mark: &Mark) -> io::Result<()> {
    write_atomic(
        root,
        Path::new(MARK),
        text(mark).as_bytes(),
        Privacy::Normal,
    )
}

/// `write`, only over a file that is still there: one a delete has taken stays gone.
pub fn rewrite(root: &Path, mark: &Mark) -> io::Result<()> {
    replace_unchanged(
        root,
        Path::new(MARK),
        |now| now.is_some(),
        text(mark).as_bytes(),
        Privacy::Normal,
    )
}

fn text(mark: &Mark) -> String {
    format!("id = \"{}\"\nmade = {}\n", mark.id, mark.made)
}
