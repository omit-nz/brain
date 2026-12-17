//! The one way a path is compared with a folder: every floor match, and `vault::under` and
//! `sessions::under` while floors are on, go through it, so no door compares a spelling the
//! others read another way.

use std::path::Path;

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
    let raw = path.to_string_lossy();
    let raw = match raw.strip_prefix(r"\\?\UNC\") {
        Some(rest) => format!(r"\\{rest}"),
        None => raw.strip_prefix(r"\\?\").unwrap_or(&raw).to_string(),
    };
    let flat = raw.replace('\\', "/");
    let resolved = if Path::new(&flat).is_absolute() || flat.starts_with("//") {
        resolve_prefix(&flat)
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

/// The longest existing ancestor of `flat` canonicalised, the rest kept as written.
fn resolve_prefix(flat: &str) -> String {
    let mut head = Path::new(flat);
    let mut tail = Vec::new();
    loop {
        if let Ok(real) = head.canonicalize() {
            let real = real.to_string_lossy().replace('\\', "/");
            let real = real.strip_prefix("//?/").unwrap_or(&real).to_string();
            tail.reverse();
            return std::iter::once(real)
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

fn fold(part: &str) -> String {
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
