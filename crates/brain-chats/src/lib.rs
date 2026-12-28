//! Chats linked into brain: `messages.db`, which is the lasting copy of what was said, and the
//! run of the reader that fills it.

mod ingest;
mod jid;
mod merge;
mod store;
pub mod supervise;

pub use store::{Chat, Link, Message, Request, Store};

/// The database's name in brain's data folder.
pub const FILE: &str = "messages.db";
