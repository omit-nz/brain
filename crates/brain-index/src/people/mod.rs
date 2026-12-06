//! People: who a call or a chat is about, and what they said yes to. It reads and writes the
//! store only.

mod consent;
mod lift;
mod name;

pub use consent::{
    Scope, Source, Unknown, Verdict, may_record, note_decline, standing, tell_decline,
};
pub use lift::{Lifted, display_name, lift};
pub use name::Name;
