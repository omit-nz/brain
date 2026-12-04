//! A vault's folder, its mark and the store's row for it.

use std::path::Path;

use brain_note::mark::{self, Mark};
use uuid::Uuid;

/// What is wrong with the mark of the vault `id` at `root`: nothing when it names `id`, or is not
/// there.
pub(crate) fn mark_problem(root: &Path, id: &str) -> Option<String> {
    let at = root.display();
    match mark::read(root) {
        Ok(None) => None,
        Ok(Some(Mark { id: named, .. })) if Uuid::parse_str(id) == Ok(named) => None,
        Ok(Some(m)) => Some(format!(
            ".brain in {at} names another vault ({}); brain keeps its own record here and leaves \
             it as it is",
            m.id
        )),
        Err(e) => Some(unreadable(root, &e)),
    }
}

/// The sentence for a mark that cannot be read.
pub(crate) fn unreadable(root: &Path, why: &mark::MarkError) -> String {
    format!(
        "brain cannot read .brain in {}: {why}; fix it or take it out, and brain will go on",
        root.display()
    )
}
