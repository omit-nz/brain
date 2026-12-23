//! What brain keeps of the screen, a window's metadata at a time. Here so far: the scrub of a
//! window's title and address, for a store to run before it keeps either; no store is built yet.
//! Nothing here reads a window's text or pixels.

mod scrub;

pub use scrub::{glued_address, scrub_title, scrub_url};
