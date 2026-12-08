//! Items: what a source's program printed about the work, each record a revision of one item,
//! with the keys that tie it to notes and the measures it reports.

mod record;

pub use record::{
    DIMS, GIST_WORDS, ID_CHARS, KEYS, Key, LABEL_CHARS, Line, Measure, NAME_CHARS, Record, Rev,
    Run, TITLE_CHARS, read_run,
};
