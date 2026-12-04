//! WhatsApp as a source of notes. It reads; it never sends.

mod backoff;
mod client;
mod link;
mod live;
mod session;

use brain_platform::keychain::Key;
use whatsapp_rust::Jid;

pub use backoff::delay as backoff_delay;
pub use client::{Deps, Ended, Event, Sender, Stop, Why, run};
pub use link::serve;
pub use live::run_live;
pub use session::{NeedsLink, SessionStore};

/// The hash a chat is known by in the store: HMAC-SHA256, under the Names key, of its address
/// without a device. Holds are matched on it, so every caller gets it here.
pub fn chat_hash(names: &Key, chat: &Jid) -> [u8; 32] {
    session::hmac(names.bytes(), chat.to_non_ad_string().as_bytes())
}
