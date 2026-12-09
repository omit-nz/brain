//! One note: frontmatter that round-trips, what a note may disclose, ids and wikilinks.

mod dates;
mod disclosure;
mod frontmatter;
pub mod gate;
pub mod guard;
mod links;
pub mod mark;
pub mod memory_trim;
mod no_ai;
mod note;
mod prose;
pub mod sharing;
mod vault;

pub use dates::{first_date, is_month};
pub use disclosure::{
    Disclosure, Place, RULES, WITHHELD, disclosure, holds_secret, holds_secret_as_written,
    is_withheld,
};
pub use frontmatter::{FmError, Frontmatter, Split, Value, text_of};
pub use links::wikilinks;
pub use no_ai::kept_from_ai;
pub use note::{Kind, Lines, Note, owner, rel_key};
pub use prose::{prose, prose_lines};
pub use vault::{
    COPY_OF, Entry, Layout, MAX_NOTE_BYTES, POSTED, Skip, Vault, Walk, is_post, is_room_copy, under,
};

/// Bidi embeddings, overrides and isolates, which reorder what a reader sees, and the tag block,
/// which spells hidden ASCII. Joiners stay: emoji and several scripts need them.
pub fn hidden(c: char) -> bool {
    matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{E0000}'..='\u{E007F}')
}
