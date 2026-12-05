//! WhatsApp as a source of notes. It reads; it never sends.

mod backoff;
mod client;
pub mod hold;
mod lines;
mod link;
mod live;
mod session;
pub mod voice;

use brain_platform::keychain::Key;
use whatsapp_rust::Jid;

pub use backoff::delay as backoff_delay;
pub use client::{Deps, Ended, Event, Stop, Why, run};
pub use lines::DayKey;
pub use link::serve;
pub use live::{live_keychain, run_live};
pub use session::{NeedsLink, SessionStore};

/// A chat's name as a list for a person or a model shows it, marked when it is a group.
pub fn listed(name: &str, group: bool) -> String {
    let group = if group { " (group)" } else { "" };
    format!("{name}{group}")
}

/// `listed`, with the name quoted. It is whatever the chat's other side made it, so it stays
/// inside its quotes.
pub fn quoted(name: &str, group: bool) -> String {
    listed(&format!("{name:?}"), group)
}

/// The hash a chat is known by in the store: HMAC-SHA256, under the Names key, of its address
/// without a device, a hosted one as the account it is. Holds are matched on it, so every caller
/// gets it here.
pub fn chat_hash(names: &Key, chat: &Jid) -> [u8; 32] {
    session::hmac(
        names.bytes(),
        chat.to_user_jid().to_non_ad_string().as_bytes(),
    )
}
