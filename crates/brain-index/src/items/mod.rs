//! Items: what a source's program printed about the work, each record a revision of one item,
//! with the keys that tie it to notes and the measures it reports.

mod read;
mod record;
mod take;

pub(crate) use read::SERVED;
pub use read::{Held, Point};
pub use record::{
    DIMS, GIST_WORDS, ID_CHARS, KEYS, Key, LABEL_CHARS, Line, Measure, NAME_CHARS, Record, Rev,
    Run, TITLE_CHARS, read_run,
};
pub(crate) use take::personal_id;
pub use take::{Counts, End, FLOOD, Outcome, held, take};

/// How a trace names the item `source_id` of the source `feed`; with `""`, the start every one of
/// that source's names shares.
pub fn trace_id(feed: &str, source_id: &str) -> String {
    format!("item:{feed}:{source_id}")
}
