//! The work graph, kept in `brain.db` beside the notes: what is owed, who owns it, what it waits
//! on and when it moved. Times are milliseconds since 1970, and every caller passes the time it
//! is. `work_clears.since` alone is whole seconds, as a room post's time is.

pub mod health;
pub mod open;
mod store;

pub use store::{BRAIN_WORK_MIGRATIONS, Work};
