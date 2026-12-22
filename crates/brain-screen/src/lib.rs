//! The screen store: what brain keeps of what was on screen, a window's metadata at a time, in one
//! file encrypted under a key in the system's secret store. Nothing here reads a window's text or
//! pixels, and nothing here hands a title, an address or an app name to a door. A window passes
//! the gates before anything of it is kept.

mod capture;
mod gate;
mod keys;
mod rules;
mod scrub;
mod store;
mod stretch;
mod types;

pub use capture::{Before, Capturer, KEEP_SECS, SAMPLE_SECS, Seen};
pub use gate::{Context, Gated, IDLE_SECS, Window, before_probe, read};
pub use keys::{Keys, SystemKeys};
pub use rules::{Lists, Rules, Unreadable};
pub use scrub::{scrub_title, scrub_url};
pub use store::{MIGRATIONS, Store};
pub use stretch::{AWAY_SECS, LONGEST_SECS, Place, Step, Stretch, Stretches};
pub use types::{Kind, Never, NewSegment};
