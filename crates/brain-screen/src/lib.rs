//! The screen store: what brain keeps of what was on screen, a window's metadata at a time, in one
//! file encrypted under a key in the system's secret store. Nothing here reads a window's text or
//! pixels, and nothing here hands a title, an address or an app name to a door.

mod hours;
mod keys;
mod scrub;
mod store;
mod types;

pub use hours::{Older, ToHours, took_over};
pub use keys::{Keys, SystemKeys};
pub use scrub::{scrub_title, scrub_url};
pub use store::{MIGRATIONS, Store};
pub use types::{Kind, Never, NewSegment};
