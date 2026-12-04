//! Who may read a note, from where it sits: the folder the person chose to share, the save folder,
//! and the folder names that are private wherever they are.

use std::path::{Component, Path, PathBuf};

use crate::{Disclosure, Layout, under, vault::INBOX};

/// Whether a folder above the file at `rel` is named `private`, `inbox` or `0-inbox`, in any case.
pub fn named_private(rel: &Path) -> bool {
    let layout = Layout::default();
    let named = [layout.private, layout.inbox, INBOX.into()];
    rel.parent().is_some_and(|folders| {
        folders.components().any(|c| {
            let Component::Normal(name) = c else {
                return false;
            };
            named
                .iter()
                .any(|n| name.eq_ignore_ascii_case(n.as_os_str()))
        })
    })
}

/// The person's choice of what is shared. Both folders are relative to the vault root; the empty
/// path is the whole vault.
pub struct Sharing {
    pub shared: Option<PathBuf>,
    pub save: PathBuf,
}

impl Sharing {
    /// What the note at `rel`, whose own lines and folders say `own`, may disclose: nothing
    /// outside the chosen folder or inside the save folder.
    pub fn effective(&self, rel: &Path, own: Disclosure) -> Disclosure {
        match &self.shared {
            // The grant is exact: a disk that tells `Work` from `work` holds two folders, and
            // one was chosen. The save folder folds case, which errs towards private.
            Some(shared) if rel.starts_with(shared) && !under(rel, &self.save) => own,
            _ => Disclosure::Private,
        }
    }
}
