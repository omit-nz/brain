//! The screen probe on Linux. The window in front and idle come from a backend for the kind of
//! session; a password field, web content and a page's address from the accessibility tree;
//! the lock from logind. A source that is missing keeps capture off, and one that stops
//! answering gates the window.

mod atspi;
mod cgroup;
mod logind;
pub mod session;
mod wayland;
mod x11;

use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;
use std::time::Instant;

use zbus::blocking::Connection;
use zbus::blocking::connection::Builder;
use zbus::zvariant::OwnedValue;

pub use self::atspi::{
    Atspi, Found, Node, Remote, TIMEOUT, WALK, Window, find, holds, holds_password,
};
pub use self::logind::Logind;
pub use self::session::Session;
pub use self::wayland::Wayland;
pub use self::x11::X11;
pub use ::atspi::{Role, State, StateSet};

use super::{AppKind, Frontmost, Os, Privacy, Probe, app_kind};

/// Why capture cannot run in this session, as `brain status` says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unavailable {
    NoDisplay,
    NoAccessibilityBus,
    AccessibilityOff,
    NoLogind,
    NoIdleSignal,
}

impl fmt::Display for Unavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Unavailable::NoDisplay => "no X11 or Wayland display in this session",
            Unavailable::NoAccessibilityBus => {
                "no accessibility bus: the desktop needs at-spi2-core running"
            }
            Unavailable::AccessibilityOff => "the desktop's accessibility switch is off",
            Unavailable::NoLogind => "logind does not know this session, so its lock can't be read",
            Unavailable::NoIdleSignal => {
                "nothing here says how long this session has been idle: not GNOME's idle monitor, logind or the X screensaver extension"
            }
        })
    }
}

/// The window in front, as a backend reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Front {
    pub app: Frontmost,
    pub window_id: Option<u64>,
    pub title: Option<String>,
}

/// What differs between an X11 and a Wayland session.
pub trait Backend: Send {
    fn front(&mut self) -> Option<Front>;
    /// Seconds since the last input; `None` when the session gives no idle signal.
    fn idle_secs(&self) -> Option<u64>;
}

/// A backend that reads nothing, so every window is gated.
pub struct Stub;

impl Backend for Stub {
    fn front(&mut self) -> Option<Front> {
        None
    }

    fn idle_secs(&self) -> Option<u64> {
        None
    }
}

pub struct LinuxProbe {
    backend: Box<dyn Backend>,
    tree: Option<Atspi>,
    logind: Option<Logind>,
    /// The window [`Probe::frontmost`] read last.
    front: Option<Front>,
    /// The accessible window of the app in front this sample, read once at its first use, by
    /// the pid it was read for.
    window: Option<(i32, Option<Window>)>,
}

impl LinuxProbe {
    /// A probe over these sources; a source that is `None` gates what it would answer.
    pub fn new(backend: Box<dyn Backend>, tree: Option<Atspi>, logind: Option<Logind>) -> Self {
        LinuxProbe {
            backend,
            tree,
            logind,
            front: None,
            window: None,
        }
    }

    /// The probe for this session, with the backend for its kind.
    pub fn open() -> Result<LinuxProbe, Unavailable> {
        let var = |name: &str| std::env::var_os(name);
        LinuxProbe::open_in(session::kind(), var)
    }

    /// The probe for the session that `var` describes, or why there can be none.
    pub fn open_with(var: impl Fn(&str) -> Option<OsString>) -> Result<LinuxProbe, Unavailable> {
        LinuxProbe::open_in(session::kind_from(&var), var)
    }

    fn open_in(
        kind: Session,
        var: impl Fn(&str) -> Option<OsString>,
    ) -> Result<LinuxProbe, Unavailable> {
        // The one check for a session with no display, before any bus is asked. X11's backend
        // connects to its display here too, so an X11 display that can't be reached is
        // `NoDisplay` whatever the bus; Wayland's is built once the bus, the tree and logind it
        // shares are open.
        let x11: Option<Box<dyn Backend>> = match kind {
            Session::None => return Err(Unavailable::NoDisplay),
            Session::X11 => {
                let display = var("DISPLAY").ok_or(Unavailable::NoDisplay)?;
                let x11 = X11::connect(&display).ok_or(Unavailable::NoDisplay)?;
                x11.idle_secs().ok_or(Unavailable::NoIdleSignal)?;
                Some(Box::new(x11))
            }
            Session::Wayland => None,
        };
        let session = session_bus(&var).ok_or(Unavailable::NoAccessibilityBus)?;
        let tree = Atspi::on_session(&session)?;
        let logind = Logind::system()
            .ok()
            .filter(Logind::answers)
            .ok_or(Unavailable::NoLogind)?;
        let backend = match x11 {
            Some(x11) => x11,
            None => Box::new(Wayland::open(tree.clone(), &session, Some(logind.clone()))?),
        };
        Ok(LinuxProbe::new(backend, Some(tree), Some(logind)))
    }

    fn front_of(&self, app: &Frontmost) -> Option<&Front> {
        self.front.as_ref().filter(|f| f.app == *app)
    }

    /// The accessible window of `app`, read from the tree once a sample, so each question
    /// about it in that sample walks the same window. Finding it and every walk of it end by
    /// one deadline, [`WALK`] from when it is read; past it, the window is gated.
    fn window(&mut self, app: &Frontmost) -> Option<(&Atspi, &Window)> {
        let tree = self.tree.as_ref()?;
        if self.window.as_ref().is_none_or(|(pid, _)| *pid != app.pid) {
            self.window = Some((app.pid, tree.window_of(app.pid, Instant::now() + WALK)));
        }
        let (_, window) = self.window.as_ref()?;
        Some((tree, window.as_ref()?))
    }
}

/// Whether no one can say that a window of this app is private: no browser on Linux is known
/// yet to say so.
fn private_unknown(id: &str) -> bool {
    matches!(app_kind(Os::Linux, id), Some(AppKind::Browser(_)))
}

/// The session bus, where the desktop's accessibility launcher is, at the address `var` names
/// or the one systemd gives each user.
fn session_bus(var: &impl Fn(&str) -> Option<OsString>) -> Option<Connection> {
    let address = match var("DBUS_SESSION_BUS_ADDRESS") {
        Some(address) => address.into_string().ok()?,
        None => {
            let runtime = PathBuf::from(var("XDG_RUNTIME_DIR")?).join("bus");
            format!("unix:path={}", escape(runtime.to_str()?))
        }
    };
    Builder::address(address.as_str())
        .ok()?
        .method_timeout(TIMEOUT)
        .build()
        .ok()
}

/// One property of the object at `path` of `service` on `bus`.
fn property(
    bus: &Connection,
    service: &str,
    path: &str,
    interface: &str,
    name: &str,
) -> Option<OwnedValue> {
    let properties = Some("org.freedesktop.DBus.Properties");
    let reply = bus.call_method(Some(service), path, properties, "Get", &(interface, name));
    reply.ok()?.body().deserialize().ok()
}

/// `value` as a D-Bus address writes it: bytes outside a short safe set as `%XX`.
fn escape(value: &str) -> String {
    let mut out = String::new();
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || b"-_/.\\*".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02x}"));
        }
    }
    out
}

impl Probe for LinuxProbe {
    fn frontmost(&mut self) -> Option<Frontmost> {
        self.front = self.backend.front();
        self.window = None;
        self.front.as_ref().map(|f| f.app.clone())
    }

    /// Linux has no secure input mode; a password field is read per window instead.
    fn secure_input(&self) -> bool {
        false
    }

    fn idle_secs(&self) -> u64 {
        self.backend.idle_secs().unwrap_or(u64::MAX)
    }

    fn screen_locked(&self) -> bool {
        self.logind.as_ref().is_none_or(Logind::locked)
    }

    fn privacy(&mut self, app: &Frontmost) -> Privacy {
        if private_unknown(&app.bundle_id) {
            Privacy::Unknown
        } else {
            Privacy::Normal
        }
    }

    fn web_area(&mut self, app: &Frontmost) -> bool {
        self.window(app).is_none_or(|(tree, w)| tree.web_area(w))
    }

    fn window_title(&mut self, app: &Frontmost) -> Option<String> {
        self.front_of(app)?.title.clone()
    }

    fn browser_url(&mut self, app: &Frontmost) -> Option<String> {
        let (tree, window) = self.window(app)?;
        tree.address(window)
    }

    fn password_present(&mut self, app: &Frontmost) -> bool {
        self.window(app)
            .is_none_or(|(tree, w)| tree.password_present(w))
    }

    fn window_id(&mut self, app: &Frontmost) -> Option<u64> {
        self.front_of(app)?.window_id
    }

    /// No Linux desktop names a window's file.
    fn document(&mut self, _app: &Frontmost) -> Option<PathBuf> {
        None
    }
}
