//! Which kind of desktop this process runs in.

use std::ffi::OsString;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Session {
    X11,
    Wayland,
    /// A text console, or a desktop whose display is not set: nothing to read.
    None,
}

/// The session of this process.
pub fn kind() -> Session {
    kind_from(|name: &str| std::env::var_os(name))
}

/// The session `var` describes: `XDG_SESSION_TYPE` names it when set, and the display it
/// names must be set too. Without it, the display a client can reach decides, Wayland first.
pub fn kind_from(var: impl Fn(&str) -> Option<OsString>) -> Session {
    let set = |name: &str| var(name).is_some_and(|v| !v.is_empty());
    let wayland = set("WAYLAND_DISPLAY");
    let x11 = set("DISPLAY");
    match var("XDG_SESSION_TYPE").as_ref().and_then(|t| t.to_str()) {
        Some("wayland") if wayland => Session::Wayland,
        Some("x11") if x11 => Session::X11,
        Some("wayland" | "x11" | "tty") => Session::None,
        _ if wayland => Session::Wayland,
        _ if x11 => Session::X11,
        _ => Session::None,
    }
}
