//! The one shortcut that works from any app, to mark this moment.

use std::ffi::OsString;

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{Error, GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

use super::App;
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

/// The key, as a person reads it.
pub const KEYS: &str = if cfg!(target_os = "macos") {
    "Control+Option+Command+K"
} else {
    "Control+Alt+Shift+K"
};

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

/// Makes what holds the key and asks it for the key, unless a press could never be `heard`. What
/// was made is kept only when the key was given.
pub fn claim<M>(
    heard: bool,
    make: impl FnOnce() -> Result<M, Error>,
    register: impl FnOnce(&M, HotKey) -> Result<(), Error>,
) -> (Shortcut, Option<M>) {
    if !heard {
        return (Shortcut::Skipped, None);
    }
    match make().and_then(|made| register(&made, key()).map(|()| made)) {
        Ok(made) => (Shortcut::Held, Some(made)),
        Err(e) => {
            eprintln!("{KEYS}: {e}");
            (refusal(&e), None)
        }
    }
}

/// What the system's no to the key means.
pub fn refusal(error: &Error) -> Shortcut {
    match error {
        Error::AlreadyRegistered(_) => Shortcut::Taken,
        _ => Shortcut::Failed,
    }
}

/// The key while it is wanted. `M` holds it, and dropping that gives it back to the system.
pub struct Key<M> {
    wanted: bool,
    _held: Option<M>,
}

impl<M> Key<M> {
    #[allow(clippy::new_without_default)] // the derive would ask it of `M` too
    pub fn new() -> Key<M> {
        Key {
            wanted: false,
            _held: None,
        }
    }

    /// Takes the key by `grab` once it is wanted, and lets it go once it is not. Says how asking
    /// went, when it asked.
    pub fn follow(
        &mut self,
        wanted: bool,
        grab: impl FnOnce() -> (Shortcut, Option<M>),
    ) -> Option<Shortcut> {
        if wanted == self.wanted {
            return None;
        }
        self.wanted = wanted;
        self._held = None;
        if !wanted {
            return None;
        }
        let (shortcut, held) = grab();
        self._held = held;
        Some(shortcut)
    }
}

/// Takes the key from the system. The key is held while the manager lives. Call it on the thread
/// that runs the event loop.
pub(super) fn grab() -> (Shortcut, Option<GlobalHotKeyManager>) {
    let heard = !cfg!(target_os = "linux") || x11_session(|name| std::env::var_os(name));
    claim(heard, GlobalHotKeyManager::new, |made, key| {
        made.register(key)
    })
}

/// Tells `app` of each press among `states`. A release arrives too, and is no press.
pub fn press(states: impl Iterator<Item = HotKeyState>, app: &mut dyn App) {
    for state in states {
        if state == HotKeyState::Pressed {
            app.pressed();
        }
    }
}

/// What the key did since this was last asked.
pub(super) fn states() -> impl Iterator<Item = HotKeyState> {
    GlobalHotKeyEvent::receiver()
        .try_iter()
        .map(|event| event.state())
}
