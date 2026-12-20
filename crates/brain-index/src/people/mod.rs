//! People: who a call or a chat is about, and what they said yes to. It reads and writes the
//! store only.

mod consent;
mod lift;
mod name;

pub use consent::{
    Card, Fact, Scope, Source, Unknown, Verdict, acknowledge_loss, card, latest_decline,
    may_record, note_decline, standing, tell_decline,
};
pub use lift::{LIFT_OPEN, Lifted, display_name, lift};
pub use name::{Name, fold_chars};
