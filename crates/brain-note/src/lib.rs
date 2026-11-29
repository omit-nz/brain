//! One note: frontmatter that round-trips, what a note may disclose, ids and wikilinks.

mod dates;
mod disclosure;
mod frontmatter;
pub mod gate;
pub mod guard;
mod links;
mod note;
mod prose;
mod vault;

pub use disclosure::{
    Disclosure, Place, RULES, WITHHELD, disclosure, holds_secret, holds_secret_as_written,
    is_withheld, listed_summary,
};
pub use frontmatter::{FmError, Frontmatter, Split, Value, text_of};
pub use links::wikilinks;
pub use note::{Kind, Note, ensure_id, reassign_id, rel_key};
pub use prose::{prose, prose_lines};
pub use vault::{Entry, Layout, MAX_NOTE_BYTES, Skip, Vault, Walk, under};
