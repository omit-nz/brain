//! Secure input, idle and the lock, as the window server keeps them for this session.

use objc2_core_foundation::{CFBoolean, CFDictionary, CFString, CFType};
use objc2_core_graphics::{
    CGEventSource, CGEventSourceStateID, CGEventType, CGSessionCopyCurrentDictionary,
};

// Apple's names for the session's keys, which the crate does not export.
const SCREEN_LOCKED: &str = "CGSSessionScreenIsLocked";
const ON_CONSOLE: &str = "kCGSSessionOnConsoleKey";

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    /// Whether any app has turned secure input on, as a password field does while focused.
    /// The header returns a `Boolean`, which is a byte, not Rust's `bool`.
    safe fn IsSecureEventInputEnabled() -> u8;
}

pub(super) fn secure_input() -> bool {
    IsSecureEventInputEnabled() != 0
}

/// Seconds since the last input of any kind in this session.
pub(super) fn idle_secs() -> Option<u64> {
    // The framework's "any input" type, which the crate does not name.
    let any = CGEventType(!0);
    let secs = CGEventSource::seconds_since_last_event_type(
        CGEventSourceStateID::CombinedSessionState,
        any,
    );
    // A float to whole seconds: `as` saturates, and NaN reads as unknown.
    (secs.is_finite() && secs >= 0.0).then_some(secs as u64)
}

/// Whether the screen is locked or this session is not the one on the console, as when
/// another user has switched in.
pub(super) fn locked() -> Option<bool> {
    let session = CGSessionCopyCurrentDictionary()?;
    let flag = |name: &str| flag_of(&session, name);
    Some(flag(SCREEN_LOCKED) == Some(true) || flag(ON_CONSOLE) != Some(true))
}

fn flag_of(session: &CFDictionary, name: &str) -> Option<bool> {
    let key = CFString::from_str(name);
    // SAFETY: the session's keys and values are CF objects.
    let session = unsafe { session.cast_unchecked::<CFType, CFType>() };
    let value = session.get(key.as_ref())?;
    Some(value.downcast_ref::<CFBoolean>()?.as_bool())
}
