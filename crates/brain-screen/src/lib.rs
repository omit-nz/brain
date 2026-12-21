//! What brain keeps of the screen. A window passes the gates before anything of it is kept, and
//! the samples that pass group into stretches, one window each. Nothing here reads a window's
//! text or pixels.

mod capture;
mod gate;
mod keys;
mod rules;
mod scrub;
mod store;
mod stretch;

pub use capture::{Before, Capturer, KEEP_SECS, SAMPLE_SECS, Seen};
pub use gate::{Context, Gated, IDLE_SECS, Window, read};
pub use keys::{Keys, SystemKeys};
pub use rules::{Kind, Lists, Never, Rules, Unreadable};
pub use scrub::{scrub_title, scrub_url};
pub use store::{MIGRATIONS, Store};
pub use stretch::{AWAY_SECS, LONGEST_SECS, Place, Step, Stretch, Stretches};

#[cfg(test)]
mod capture_tests;
