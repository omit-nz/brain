//! The screen store and its capture loop. brain keeps a private, encrypted record of what was on
//! screen so the person can delete and count it; nothing here reads it back as text.

mod capture;
mod clean;
mod never;
mod store;
mod types;

pub use capture::{Attributor, Capturer, IDLE_SECS, OCR_MIN_CHARS, SAMPLE_SECS, Tick};
pub use clean::{scrub_text, scrub_title, scrub_url};
pub use never::Never;
pub use store::{FILE, Key, MIGRATIONS, Store};
pub use types::{AppRow, DomainRow, LinkKind, NewSegment, Purge, Source};

#[cfg(test)]
mod store_tests;

#[cfg(test)]
mod capture_tests;
#[cfg(test)]
mod clean_tests;
