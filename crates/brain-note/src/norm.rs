//! The one way a path is compared with a folder: every floor match, and `vault::under` and
//! `sessions::under` while floors are on, go through it, so no door compares a spelling the
//! others read another way.

use std::path::{Path, PathBuf};

use unicode_normalization::UnicodeNormalization;

/// `path` as one comparable string: Windows verbatim prefixes stripped, an existing prefix
/// resolved through links, `/` separators, `.` dropped, each part in NFC and lower case. A path
/// with `..` in it has no such form, and a caller meets the strictest floor for it.
///
/// The fold is simple lower case, not the full case fold: a disk that folds `ss` and `ß` together
/// reaches a folder through a spelling this does not equate, and Windows trailing dots, spaces and
/// short names are not mapped unless the prefix exists to canonicalise. No crate in the lockfile
/// does the full fold. A note's path comes from the vault walk, so this matters for a session's
/// working folder, which a tool states.
pub fn normalise(path: &Path) -> Option<String> {
    let flat = plain(path);
    let resolved = if Path::new(&flat).is_absolute() || flat.starts_with("//") {
        resolve_prefix(&flat, |p| p.canonicalize())
    } else {
        flat
    };
    let mut parts = Vec::new();
    for part in resolved.split('/') {
        match part {
            "" | "." => {}
            ".." => return None,
            part => parts.push(fold(part)),
        }
    }
    Some(parts.join("/"))
}

/// `path` with `/` separators and no Windows verbatim prefix.
fn plain(path: &Path) -> String {
    let flat = path.to_string_lossy().replace('\\', "/");
    match flat.strip_prefix("//?/UNC/") {
        Some(share) => format!("//{share}"),
        None => flat.strip_prefix("//?/").unwrap_or(&flat).to_string(),
    }
}

/// The longest existing ancestor of `flat` canonicalised, the rest kept as written.
fn resolve_prefix(flat: &str, canonical: impl Fn(&Path) -> std::io::Result<PathBuf>) -> String {
    let mut head = Path::new(flat);
    let mut tail = Vec::new();
    loop {
        if let Ok(real) = canonical(head) {
            tail.reverse();
            return std::iter::once(plain(&real))
                .chain(tail)
                .collect::<Vec<_>>()
                .join("/");
        }
        match (head.parent(), head.file_name()) {
            (Some(parent), Some(name)) => {
                tail.push(name.to_string_lossy().into_owned());
                head = parent;
            }
            _ => return flat.to_string(),
        }
    }
}

/// `part` as two spellings of one name agree: its accents and its case folded.
pub fn fold(part: &str) -> String {
    part.nfc()
        .collect::<String>()
        .to_lowercase()
        .nfc()
        .collect()
}

/// Whether the normalised `path` is the normalised `folder` or inside it; the empty folder is
/// the whole vault.
pub fn within(path: &str, folder: &str) -> bool {
    folder.is_empty()
        || path == folder
        || path
            .strip_prefix(folder)
            .is_some_and(|rest| rest.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Windows canonicalises a share to its verbatim `UNC` spelling, which no other system
    /// returns, so the answer is given here.
    #[test]
    fn a_canonicalised_share_loses_its_verbatim_prefix() {
        for (real, plain) in [
            (r"\\?\UNC\srv\share", "//srv/share"),
            (r"\\?\C:\Vault", "C:/Vault"),
        ] {
            assert_eq!(resolve_prefix("//x", |_| Ok(PathBuf::from(real))), plain);
        }
    }
}
