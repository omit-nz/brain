//! The client of team sync. It keeps the chain of each log (`sync.db`), applies what the relay
//! serves to a shared folder, and joins, removes and recovers, over a `Transport` it is handed.
//! It holds no HTTP client and reads no clock: `brain` provides both.

pub mod adds;
pub mod folder;
pub mod join;
pub mod keys;
pub mod kit;
pub mod log;
pub mod merge;
pub mod pass;
pub mod recovery;
pub mod remove;
pub mod state;
pub mod team;
#[cfg(feature = "testing")]
pub mod testing;
pub mod threads;
mod transport;
mod waiter;
pub mod wipe;

pub use folder::FolderError;
pub use keys::{Access, Keys, Secrets, SystemSecrets};
pub use log::{Applied, Local, Pulled, Pushed, SkipReason, Skipped, SyncError, pull, push};
pub use state::{FileRow, Intent, Origin, State, WipeRecord};
pub use transport::{Offline, Pushes, Transport};
pub use waiter::{Timer, Waiter, Woken};
