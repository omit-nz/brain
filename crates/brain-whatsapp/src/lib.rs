//! The WhatsApp helper brain runs: it holds the WhatsApp session, numbers what the library reports
//! into its spool, and talks to brain over its own stdin and stdout. It keeps no media state and
//! decides nothing: brain asks, the helper fetches.

pub mod client;
pub mod history;
pub mod logging;
pub mod map;
pub mod media;
mod run;
mod session;

pub use run::{Batch, Exit, Fetch, Wa, run};
pub use session::{claim, end_session, lock};
