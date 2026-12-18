//! The client of team sync. It keeps the chain of each log (`sync.db`), applies what the relay
//! serves to a shared folder, and joins, removes and recovers, over a `Transport` it is handed.
//! It holds no HTTP client and reads no clock: `brain` provides both.

pub mod state;
mod transport;
mod waiter;

pub use state::{FileRow, Intent, Origin, State, WipeRecord};
pub use transport::{Offline, Pushes, Transport};
pub use waiter::{Waiter, Woken};
