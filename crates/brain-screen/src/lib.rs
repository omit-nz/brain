//! The screen store: what brain keeps of what was on screen, a window's metadata at a time, in one
//! file encrypted under a key in the system's secret store. Nothing here reads a window's text or
//! pixels, and nothing here hands a title, an address or an app name to a door.

mod keys;
mod rules;
mod scrub;
mod store;
mod types;

pub use keys::{Keys, SystemKeys};
pub use rules::{Gated, Rules, Unreadable};
pub use scrub::{glued_address, scrub_title, scrub_url};
pub use store::{LONGEST_SECS, MIGRATIONS, SAMPLE_SECS, Store};
pub use types::{Kind, Never, NewSegment};
