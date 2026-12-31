//! Chats linked into brain: `messages.db`, which is the lasting copy of what was said.

mod ingest;
mod jid;
mod merge;
mod search;
mod store;
pub mod supervise;

pub use search::Hit;
pub use store::{Chat, Link, Message, Request, Store};

/// The database's name in brain's data folder.
pub const FILE: &str = "messages.db";
