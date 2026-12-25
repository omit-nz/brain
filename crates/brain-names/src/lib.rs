//! Which lines of a text name an entry of a list. A name is found however it is spelled: in any
//! case or Unicode form, with or without accents, escaped, or with other signs between its parts.

mod find;
mod fold;
mod legacy;
mod list;
mod paths;

use std::sync::LazyLock;

use regex::Regex;

pub use find::Edge;
pub use fold::{MOST_BYTES, TOO_LONG, UNSEEN, UNSEEN_CLASS};
pub use legacy::{Listed, Said, UNREAD};
pub use list::{Names, Unusable};
pub use paths::expand;

/// What may stand between the parts of a name, and the only signs a name wraps over lines across.
const SEPARATOR: &str = r"[\s_\p{Pd}\p{Cc}\x{2212}./+'\x{2019}]";

/// A run of `SEPARATOR` characters.
static SEPARATORS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!("{SEPARATOR}+")).expect("a fixed pattern"));
