//! The screen store and its capture loop. brain keeps a private, encrypted record of what was on
//! screen so the person can delete and count it; nothing here reads it back as text.

mod never;
mod store;
mod types;

pub use never::Never;
pub use store::{FILE, Key, MIGRATIONS, Store};
pub use types::{AppRow, DomainRow, LinkKind, NewSegment, Purge, Source};

#[cfg(test)]
mod store_tests;
