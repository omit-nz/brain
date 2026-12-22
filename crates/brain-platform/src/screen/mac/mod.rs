//! The screen probe on macOS. The app in front comes from the workspace, its window's title,
//! file, web content and password fields from the accessibility tree, a Chromium browser's
//! address and private mode from AppleScript, and secure input, idle and the lock from the
//! window server. Without the Accessibility grant there is no probe, and what cannot be read
//! gates the window.

mod ax;
mod browser;
mod capturer;
mod front;
mod input;
mod permission;

use std::fmt;
use std::path::PathBuf;
use std::time::Instant;

pub use self::ax::document_path;
pub use self::browser::Osascript;
pub(super) use self::capturer::held_by_another;
pub use self::permission::{Grants, Lapse, Permission, SystemGrants, ask, screen_recording_lapse};

use self::ax::{BUDGET, Found, WALK, find};
use self::front::System;

use super::{AppKind, Engine, Frontmost, Os, Privacy, Probe, app_kind};

/// Why capture cannot run, as `brain status` says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unavailable {
    NoAccessibility,
}

impl fmt::Display for Unavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Unavailable::NoAccessibility => {
                "brain is not allowed Accessibility in System Settings, Privacy & Security"
            }
        })
    }
}

/// A read macOS did not answer, as against an attribute the element does not have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unread;

/// The calls the probe makes to macOS, so a test can answer them.
pub trait Mac: Send {
    /// One element of an app's accessibility tree.
    type Element: Clone;

    /// Whether this process holds the Accessibility grant.
    fn trusted(&self) -> bool;
    fn frontmost(&self) -> Option<Frontmost>;
    fn secure_input(&self) -> bool;
    /// Seconds since the last input; `None` when it cannot be read.
    fn idle_secs(&self) -> Option<u64>;
    /// Whether the screen is locked or the session is off the console; `None` when unread.
    fn locked(&self) -> Option<bool>;
    /// The window server's number for the front window of `pid`.
    fn window_number(&self, pid: i32) -> Option<u64>;
    fn focused_window(&self, pid: i32) -> Option<Self::Element>;
    /// An attribute as a string (a URL as its text); `Ok(None)` when the element has none.
    fn attribute(&self, element: &Self::Element, name: &str) -> Result<Option<String>, Unread>;
    fn children(&self, element: &Self::Element) -> Result<Vec<Self::Element>, Unread>;
}

pub struct MacProbe<M: Mac> {
    mac: M,
    script: Osascript,
}

impl MacProbe<System> {
    /// The probe for this Mac, or why there can be none.
    pub fn open() -> Result<MacProbe<impl Mac>, Unavailable> {
        let var = |name: &str| std::env::var_os(name);
        MacProbe::with(System, Osascript::from_var(var))
    }
}

impl<M: Mac> MacProbe<M> {
    /// A probe over these calls; none without the Accessibility grant.
    pub fn with(mac: M, script: Osascript) -> Result<MacProbe<M>, Unavailable> {
        if !mac.trusted() {
            return Err(Unavailable::NoAccessibility);
        }
        Ok(MacProbe { mac, script })
    }

    /// The window `app` has focused, read afresh, so each question walks the window as it is.
    fn window(&self, app: &Frontmost) -> Option<M::Element> {
        self.mac.focused_window(app.pid)
    }

    /// Whether an element with `role` is anywhere in the window of `app`; `true` unless a
    /// walk read every element and found none.
    fn holds(&self, app: &Frontmost, role: &str) -> bool {
        let Some(window) = self.window(app) else {
            return true;
        };
        let until = Instant::now() + WALK;
        let found = find(&self.mac, &window, BUDGET, until, |e| {
            ax::is(&self.mac, e, role)
        });
        !matches!(found, Found::No)
    }
}

fn kind(app: &Frontmost) -> Option<AppKind> {
    app_kind(Os::Mac, &app.bundle_id)
}

impl<M: Mac> Probe for MacProbe<M> {
    /// The app in front, while the Accessibility grant holds: a grant taken back reads none.
    fn frontmost(&mut self) -> Option<Frontmost> {
        if !self.mac.trusted() {
            return None;
        }
        self.mac.frontmost()
    }

    fn secure_input(&self) -> bool {
        self.mac.secure_input()
    }

    fn idle_secs(&self) -> u64 {
        self.mac.idle_secs().unwrap_or(u64::MAX)
    }

    fn screen_locked(&self) -> bool {
        self.mac.locked().unwrap_or(true)
    }

    /// Chromium browsers say whether the front window is incognito; no other browser on
    /// macOS is known yet to say whether a window is private.
    fn privacy(&mut self, app: &Frontmost) -> Privacy {
        match kind(app) {
            Some(AppKind::Browser(Engine::Chromium)) => self.script.mode(&app.bundle_id),
            Some(AppKind::Browser(Engine::Other)) => Privacy::Unknown,
            _ => Privacy::Normal,
        }
    }

    fn web_area(&mut self, app: &Frontmost) -> bool {
        self.holds(app, ax::WEB_AREA)
    }

    fn window_title(&mut self, app: &Frontmost) -> Option<String> {
        let window = self.window(app)?;
        self.mac.attribute(&window, ax::TITLE).ok().flatten()
    }

    /// A Chromium browser's address by AppleScript, any other browser's from the web area in
    /// its window; an app that is no browser has none.
    fn browser_url(&mut self, app: &Frontmost) -> Option<String> {
        match kind(app)? {
            AppKind::Browser(Engine::Chromium) => self.script.address(&app.bundle_id),
            AppKind::Browser(Engine::Other) => {
                let window = self.window(app)?;
                ax::address(&self.mac, &window, Instant::now() + WALK)
            }
            _ => None,
        }
    }

    fn password_present(&mut self, app: &Frontmost) -> bool {
        self.holds(app, ax::SECURE_TEXT_FIELD)
    }

    fn window_id(&mut self, app: &Frontmost) -> Option<u64> {
        self.mac.window_number(app.pid)
    }

    fn document(&mut self, app: &Frontmost) -> Option<PathBuf> {
        let window = self.window(app)?;
        let url = self.mac.attribute(&window, ax::DOCUMENT).ok()??;
        document_path(&url)
    }
}
