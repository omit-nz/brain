//! The one shortcut that works from any app, to mark this moment.

use std::ffi::OsString;

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{Error, GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

use crate::screen::session::{Session, kind_from};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shortcut {
    Held,
    /// Another app holds the key.
    Taken,
    /// The system would not give it for any other reason.
    Failed,
    /// This session cannot deliver it, so it was not asked for.
    Skipped,
}

/// Control Option Command K on macOS, Control Alt Shift K elsewhere.
fn key() -> HotKey {
    let third = if cfg!(target_os = "macos") {
        Modifiers::META
    } else {
        Modifiers::SHIFT
    };
    HotKey::new(
        Some(Modifiers::CONTROL | Modifiers::ALT | third),
        Code::KeyK,
    )
}

/// Whether a Linux session is X11, read as capture reads it. On Wayland, or with no display,
/// asking for a key says yes and it never fires.
pub fn x11_session(var: impl Fn(&str) -> Option<OsString>) -> bool {
    kind_from(var) == Session::X11
}

/// Asks `register` for the key, unless a press could never be `heard`.
pub fn claim(heard: bool, register: impl FnOnce(HotKey) -> Shortcut) -> Shortcut {
    if heard {
        register(key())
    } else {
        Shortcut::Skipped
    }
}

/// What the system's no to the key means.
pub fn refusal(error: &Error) -> Shortcut {
    match error {
        Error::AlreadyRegistered(_) => Shortcut::Taken,
        _ => Shortcut::Failed,
    }
}

/// Takes the key from the system. The key is held while the manager lives. Call it on the thread
/// that runs the event loop.
pub(super) fn grab() -> (Shortcut, Option<GlobalHotKeyManager>) {
    let heard = !cfg!(target_os = "linux") || x11_session(|name| std::env::var_os(name));
    let mut manager = None;
    let shortcut = claim(heard, |key| match GlobalHotKeyManager::new() {
        Ok(made) => match manager.insert(made).register(key) {
            Ok(()) => Shortcut::Held,
            Err(e) => refusal(&e),
        },
        Err(_) => Shortcut::Failed,
    });
    (shortcut, manager)
}

/// A release arrives too, and is no press.
pub fn counts(state: HotKeyState) -> bool {
    state == HotKeyState::Pressed
}

/// Whether the key went down since this was last asked.
pub(super) fn pressed() -> bool {
    GlobalHotKeyEvent::receiver()
        .try_iter()
        .filter(|event| counts(event.state()))
        .count()
        > 0
}
