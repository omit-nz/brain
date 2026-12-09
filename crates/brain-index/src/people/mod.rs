//! People: who a call or a chat is about, and what they said yes to. It reads and writes the
//! store only.

mod consent;
mod name;

pub use consent::{
    HeldNames, Scope, Source, Unknown, Verdict, held_names, may_record, names_in, note_decline,
};
pub use name::{Name, fold_chars, is_silent};
