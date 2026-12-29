//! What is never synced, in either direction, and which paths are taken from a teammate at all.

use std::path::{Component, Path, PathBuf};

use brain_note::sharing::named_private;
use brain_note::{
    Audience, Disclosure, Place, Split, Vault, disclosure, held_from, holds_secret, under,
    under_with,
};
use brain_platform::fs::is_link;
use brain_wire::Refused;

use super::Excluded;

/// A larger file is left out and named in status.
const MOST_BYTES: usize = 1 << 20;

/// A path from a teammate: relative, normal components only, ends `.md`, no control characters.
/// Its separator is `/` on every system, so a `\` is refused: Windows would read it as one.
pub fn safe_path(path: &str) -> Result<PathBuf, Refused> {
    let plain = |part: &str| {
        !matches!(part, "" | "." | "..") && !part.contains(|c: char| c == '\\' || c.is_control())
    };
    // `C:` and `C:name` both lead out of any folder on Windows.
    let drive = matches!(path.as_bytes(), [letter, b':', ..] if letter.is_ascii_alphabetic());
    let out = PathBuf::from(path);
    if drive || !path.split('/').all(plain) || out.extension().is_none_or(|e| e != "md") {
        return Err(Refused::Malformed);
    }
    Ok(out)
}

/// The one rule of what is never synced, used on what is sent and on what arrives. `rel` is
/// relative to the vault. The save folder is config, so it is passed in. It refuses whatever the
/// vault walk skips. A body that cannot be read as text says nothing of who may see it, so it is
/// kept as `visibility: private` is.
pub fn excluded(vault: &Vault, save: &Path, rel: &Path, body: &[u8]) -> Option<Excluded> {
    if let Some(why) = by_path(vault, save, rel) {
        return Some(why);
    }
    if body.len() > MOST_BYTES {
        return Some(Excluded::TooLarge);
    }
    let Ok(text) = std::str::from_utf8(body) else {
        return Some(Excluded::VisibilityPrivate);
    };
    if holds_secret(text) {
        return Some(Excluded::HoldsSecret);
    }
    (disclosure(&Split::parse(text), Place::Kept) != Disclosure::Shared)
        .then_some(Excluded::VisibilityPrivate)
}

/// Whether a filter holds this very text from a model, which a teammate may read it with. The index
/// may know an older one.
pub(super) fn filtered(body: &[u8]) -> bool {
    let text = std::str::from_utf8(body);
    text.is_ok_and(|text| held_from(&Split::parse(text), Audience::Model))
}

/// The part of the rule that needs no body.
pub(super) fn by_path(vault: &Vault, save: &Path, rel: &Path) -> Option<Excluded> {
    let mut names = Vec::new();
    for part in rel.components() {
        let Component::Normal(name) = part else {
            return Some(Excluded::Outside);
        };
        names.push(name.to_string_lossy());
    }
    if names.is_empty() {
        return Some(Excluded::Outside);
    }
    let layout = &vault.layout;
    if names.iter().any(|n| n.starts_with('.')) {
        return Some(Excluded::Hidden);
    }
    // Before the underscore rule, which the archive's own name would meet.
    if under(rel, &layout.archive) {
        return Some(Excluded::Archive);
    }
    if names.iter().any(|n| n.starts_with('_')) {
        return Some(Excluded::Underscore);
    }
    let mut at = vault.root.clone();
    for part in rel.components() {
        at.push(part);
        if is_link(&at) {
            return Some(Excluded::Link);
        }
    }
    if layout.is_memory(rel) {
        return Some(Excluded::Memory);
    }
    // By the one path normaliser in every build: a disk takes another case or Unicode form of a
    // letter for the same folder.
    if under_with(true, rel, save) {
        return Some(Excluded::SaveFolder);
    }
    match layout.place(rel) {
        Place::Inbox => return Some(Excluded::Inbox),
        Place::Private => return Some(Excluded::Private),
        Place::Kept => {}
    }
    if named_private(rel) {
        let inbox = names.iter().any(|n| {
            n.eq_ignore_ascii_case("inbox")
                || layout
                    .inbox
                    .to_str()
                    .is_some_and(|i| n.eq_ignore_ascii_case(i))
        });
        return Some(if inbox {
            Excluded::Inbox
        } else {
            Excluded::Private
        });
    }
    rel.extension()
        .is_none_or(|e| e != "md")
        .then_some(Excluded::Outside)
}
