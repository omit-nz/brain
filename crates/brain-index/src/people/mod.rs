//! People: who a call or a chat is about, and what they said yes to. It reads and writes the
//! store only.

mod consent;
mod name;

pub(crate) use consent::may_record_on;
pub use consent::{Scope, Source, Unknown, Verdict, may_record, note_decline};
pub use name::{Name, fold_chars};
