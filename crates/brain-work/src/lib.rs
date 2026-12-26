//! The work graph, kept in `work.db` beside the index: what is owed, who owns it, what it waits
//! on and when it moved. Times are milliseconds since 1970, and every caller passes the time it
//! is. `work_clears.since` alone is whole seconds, as a room post's time is.

mod applier;
pub mod clears;
pub mod late;
pub mod open;
mod store;
pub mod verbs;
pub mod wakes;

pub use applier::{drop_follow_up_post, set_follow_up_post, set_wake_posted};
pub use late::set_late_posted;
pub use store::{FILE, MIGRATIONS, Names, Work, copy_today, set_aside};
