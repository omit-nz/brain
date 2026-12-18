//! The one shortcut that works from any app, to mark this moment.

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shortcut {
    Held,
    /// Another app holds the key, or the system would not give it.
    Refused,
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

/// Whether a Linux session is X11. On Wayland, or with no display, asking for a key says yes and
/// it never fires.
pub fn x11_session(var: impl Fn(&str) -> Option<String>) -> bool {
    let set = |name| var(name).is_some_and(|v| !v.is_empty());
    set("DISPLAY")
        && !set("WAYLAND_DISPLAY")
        && var("XDG_SESSION_TYPE").as_deref() != Some("wayland")
}

/// Asks `register` for the key, unless a press could never be `heard`.
pub fn claim(heard: bool, register: impl FnOnce(HotKey) -> bool) -> Shortcut {
    match heard.then(|| register(key())) {
        Some(true) => Shortcut::Held,
        Some(false) => Shortcut::Refused,
        None => Shortcut::Skipped,
    }
}

/// Takes the key from the system. The key is held while the manager lives. Call it on the thread
/// that runs the event loop.
pub(super) fn grab() -> (Shortcut, Option<GlobalHotKeyManager>) {
    let heard = !cfg!(target_os = "linux") || x11_session(|name| std::env::var(name).ok());
    let mut manager = None;
    let shortcut = claim(heard, |key| {
        GlobalHotKeyManager::new().is_ok_and(|made| manager.insert(made).register(key).is_ok())
    });
    (shortcut, manager)
}

/// Whether the key went down since this was last asked.
pub(super) fn pressed() -> bool {
    GlobalHotKeyEvent::receiver()
        .try_iter()
        .filter(|event| event.state() == HotKeyState::Pressed)
        .count()
        > 0
}
