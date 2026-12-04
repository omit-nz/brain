//! WhatsApp as a source of notes. It reads; it never sends.

mod session;

use brain_platform::keychain::Key;
use whatsapp_rust::Jid;

pub use session::{NeedsLink, SessionStore};

/// The hash a chat is known by in the store: HMAC-SHA256, under the Names key, of its address
/// without a device. Holds are matched on it, so every caller gets it here.
pub fn chat_hash(names: &Key, chat: &Jid) -> [u8; 32] {
    session::hmac(names.bytes(), chat.to_non_ad_string().as_bytes())
}
