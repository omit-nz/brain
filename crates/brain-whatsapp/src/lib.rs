//! The WhatsApp helper brain runs: it holds the WhatsApp session, numbers what the library reports
//! into its spool, and talks to brain over its own stdin and stdout. It keeps no media state and
//! decides nothing: brain asks, the helper fetches.

pub mod client;
mod forward;
pub mod history;
pub mod logging;
pub mod map;
pub mod media;
mod run;
mod session;
mod stdin;

pub use forward::forward;
pub use run::{Batch, Exit, Fetch, Wa, run};
pub use session::{claim, end_session, lock, run_to_end, store_path};
pub use stdin::detached;
