//! What brain keeps of the screen. A window passes the gates before anything of it is kept, and
//! the samples that pass group into stretches, one window each. Nothing here reads a window's
//! text or pixels.

mod gate;
mod rules;

pub use gate::{Context, Gated, IDLE_SECS, Window, read};
pub use rules::{Kind, Lists, Never, Rules, Unreadable};
