//! Secure input, idle and the lock, as the window server keeps them for this session.

use objc2_core_foundation::{CFBoolean, CFDictionary, CFString, CFType};
use objc2_core_graphics::{
    CGEventSource, CGEventSourceStateID, CGEventType, CGSessionCopyCurrentDictionary,
};

// Apple's names for the session's keys, which the crate does not export.
const SCREEN_LOCKED: &str = "CGSSessionScreenIsLocked";
const ON_CONSOLE: &str = "kCGSSessionOnConsoleKey";
const LOGIN_DONE: &str = "kCGSessionLoginDoneKey";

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

/// Whether the screen is locked or the session is not ready for its person, as when another
/// user has switched in.
pub(super) fn locked() -> Option<bool> {
    let session = CGSessionCopyCurrentDictionary()?;
    Some(session_locked(&session))
}

/// Whether `session` is locked: its lock key is there and not `false`, or it is not both on
/// the console and done logging in. A value of a kind macOS is not known to send reads locked.
pub(super) fn session_locked(session: &CFDictionary) -> bool {
    // SAFETY: the session's keys and values are CF objects.
    let session = unsafe { session.cast_unchecked::<CFType, CFType>() };
    let value = |name: &str| session.get(CFString::from_str(name).as_ref());
    let is =
        |name, want| value(name).is_some_and(|v| v.downcast_ref() == Some(CFBoolean::new(want)));
    let screen = value(SCREEN_LOCKED).is_some() && !is(SCREEN_LOCKED, false);
    screen || !is(ON_CONSOLE, true) || !is(LOGIN_DONE, true)
}

#[cfg(test)]
#[path = "input_tests.rs"]
mod tests;
