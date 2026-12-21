//! The screen store, and the hours its closed segments become. brain keeps a private record of
//! what was on screen so the person can delete and count it; nothing here reads it back as text.

mod hours;
mod store;

pub use hours::{ToHours, took_over};
pub use store::{MIGRATIONS, NewSegment, Store};
