//! Which lines of a text name an entry of a list. A name is found however it is spelled: in any
//! case or Unicode form, with or without accents, escaped, or with other signs between its parts.

mod allow;
mod find;
mod fold;
mod git;
mod legacy;
mod list;
mod paths;
mod records;
mod seen;
mod sources;
mod tracked;

use std::sync::LazyLock;

use regex::Regex;

pub use allow::{Allow, Judge};
pub use find::Edge;
pub use fold::{MOST_BYTES, TOO_LONG, UNSEEN, UNSEEN_CLASS, plain_letter};
pub use legacy::{Listed, Said, UNREAD};
pub use list::{Names, Unusable};
pub use paths::expand;
pub use records::{Record, Records};
pub use seen::{
    Damaged, Gone, SEEN_FILE, Waiting, accept, compare, held, hold, holds_all, release, remember,
    try_release,
};
pub use sources::{NoGitSource, SOURCES_FILE, Source, Wanted, error_line, full_id, load};

/// What may stand between the parts of a name, and the only signs a name wraps over lines across.
const SEPARATOR: &str = r"[\s_\p{Pd}\p{Cc}\x{2212}./+'\x{2019}]";

/// A run of `SEPARATOR` characters.
static SEPARATORS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!("{SEPARATOR}+")).expect("a fixed pattern"));
