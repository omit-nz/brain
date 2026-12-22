//! What brain keeps of the screen, a window's metadata at a time. Here so far: the scrub of a
//! window's title and address, which the screen store runs before it writes either. Nothing here
//! reads a window's text or pixels.

mod scrub;

pub use scrub::{scrub_title, scrub_url};
