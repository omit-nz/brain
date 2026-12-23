//! Paths as `sync.db` and the log spell them, and the names a note can be given beside another.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use brain_note::{Vault, rel_key};
use brain_platform::fs::{is_folder, rename_within};
use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization;

use super::FolderError;

/// A shared folder that is there, as the vault and as `sync.db` know it.
pub(crate) struct Shared {
    /// The folder, relative to the vault.
    pub rel: PathBuf,
    /// The folder's own absolute path.
    pub at: PathBuf,
}

pub(crate) fn shared(vault: &Vault, folder: &Path) -> Result<Shared, FolderError> {
    if !is_folder(folder) {
        return Err(FolderError::Away);
    }
    let at = folder.canonicalize()?;
    let rel = at
        .strip_prefix(&vault.root)
        .map_err(|_| anyhow::anyhow!("a shared folder is inside the vault"))?
        .to_path_buf();
    Ok(Shared { rel, at })
}

pub(crate) fn sha(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// The form two names share when a disk that ignores case or Unicode form would take them for one.
pub(super) fn fold(path: &str) -> String {
    path.nfc()
        .collect::<String>()
        .to_lowercase()
        .nfc()
        .collect()
}

/// `path` with `add` between its stem and `.md`.
pub(super) fn beside(path: &str, add: &str) -> String {
    let stem = path.strip_suffix(".md").unwrap_or(path);
    format!("{stem}{add}.md")
}

/// The `n`th spelling of `path`: itself, then `Name (2).md` and on.
pub(super) fn numbered(path: &str, n: u32) -> String {
    match n {
        1 => path.to_string(),
        n => beside(path, &format!(" ({n})")),
    }
}

/// Renames the file at `from` to its first numbered spelling that is not `promised` and that no
/// file has, and returns that. A file that has gone leaves its name just the same.
pub(super) fn aside(
    vault: &Vault,
    shared: &Shared,
    from: &str,
    promised: impl Fn(&str) -> bool,
) -> std::io::Result<String> {
    let mut n = 2;
    loop {
        let to = numbered(from, n);
        n += 1;
        if promised(&to) {
            continue;
        }
        let (at, free) = (in_vault(shared, from), in_vault(shared, &to));
        match rename_within(&vault.root, &at, &free) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
            _ => return Ok(to),
        }
    }
}

/// Whether `held` is `want` or a numbered spelling of it.
pub(super) fn spells(held: &str, want: &str) -> bool {
    let number = || {
        let stem = want.strip_suffix(".md")?;
        let rest = held.strip_prefix(stem)?.strip_suffix(").md")?;
        rest.strip_prefix(" (")?.parse::<u32>().ok()
    };
    held == want || number().is_some()
}

/// What a conflict copy of `path` is called: this computer's text, named for this computer and
/// for when the version that kept the name was written, in UTC.
pub(super) fn conflict_name(path: &str, computer: &str, at_ms: u64) -> String {
    let at = i64::try_from(at_ms)
        .ok()
        .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
        .unwrap_or(jiff::Timestamp::UNIX_EPOCH);
    let at = at
        .to_zoned(jiff::tz::TimeZone::UTC)
        .strftime("%Y-%m-%d %H%M");
    let add = format!(" (conflict, {}, {at})", reduced(computer));
    // Room under 255 bytes for the addition and for a number after it.
    let (folders, name) = path.rsplit_once('/').map_or(("", path), |(f, n)| (f, n));
    let stem = name.strip_suffix(".md").unwrap_or(name);
    let stem = &stem[..stem.floor_char_boundary(240usize.saturating_sub(add.len()))];
    let slash = if folders.is_empty() { "" } else { "/" };
    format!("{folders}{slash}{stem}{add}.md")
}

/// A computer's name as a part of a file name.
fn reduced(name: &str) -> String {
    let kept: String = name
        .chars()
        .filter(|c| !c.is_control() && !"/\\<>:\"|?*".contains(*c))
        .take(40)
        .collect();
    match kept.trim() {
        "" => "computer".into(),
        kept => kept.into(),
    }
}

/// `path` inside the shared folder, spelled from the vault. A part at a time: the vault's root
/// is a verbatim path on Windows, where a `/` left in a joined name is no separator.
pub(crate) fn in_vault(shared: &Shared, path: &str) -> PathBuf {
    let mut rel = shared.rel.clone();
    rel.extend(path.split('/'));
    rel
}

/// The one Unicode form of a name, so that a disk that hands back another is not read as a move.
pub(super) fn composed(path: &str) -> String {
    path.nfc().collect()
}

/// The spelling of `rel` that `State`'s marks use.
pub(super) fn key(rel: &Path) -> String {
    rel_key(rel)
}
