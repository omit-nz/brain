//! Paths as `sync.db` and the log spell them.

use std::path::{Path, PathBuf};

use brain_note::{Vault, rel_key};
use brain_platform::fs::is_folder;
use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization;

use super::FolderError;

/// A shared folder that is there, as the vault and as `sync.db` know it.
pub(super) struct Shared {
    /// The folder, relative to the vault.
    pub rel: PathBuf,
    /// The folder's own absolute path.
    pub at: PathBuf,
}

pub(super) fn shared(vault: &Vault, folder: &Path) -> Result<Shared, FolderError> {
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

pub(super) fn sha(bytes: &[u8]) -> [u8; 32] {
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

/// `path` inside the shared folder, spelled from the vault. A part at a time: the vault's root
/// is a verbatim path on Windows, where a `/` left in a joined name is no separator.
pub(super) fn in_vault(shared: &Shared, path: &str) -> PathBuf {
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
