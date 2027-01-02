//! One note: frontmatter that round-trips, what a note may disclose, ids and wikilinks.

mod dates;
mod disclosure;
mod escapes;
mod filter;
pub mod floor;
mod frontmatter;
pub mod gate;
pub mod guard;
mod links;
pub mod mark;
pub mod memory_trim;
mod no_ai;
pub mod norm;
mod note;
mod prose;
mod redact;
pub mod script;
mod secrets;
pub mod sharing;
mod vault;

pub use dates::{first_date, is_month};
pub use disclosure::{
    Disclosure, Place, RULES, WITHHELD, disclosure, holds_secret, holds_secret_as_written,
    is_withheld,
};
pub use escapes::whole_escapes;
pub use filter::{Audience, FILTERS, Filter, any_held_from, filter_named, held_from, matching};
pub use frontmatter::{FmError, Frontmatter, Split, Value, text_of};
pub use links::wikilinks;
pub use no_ai::kept_from_ai;
pub use note::{
    Kind, Lines, Note, SUPERSEDES, owner, posted_at, posted_day, rel_key, supersedes_of,
};
pub use prose::{prose, prose_lines};
pub use redact::{Redacted, SecretKind, redact};
pub use vault::{
    COPY_OF, Entry, INBOX, Layout, MAX_NOTE_BYTES, POSTED, SLIP_OF, Skip, Vault, Walk, is_post,
    is_room_copy, look_under, read_file, under, under_with,
};
