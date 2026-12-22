//! The screen probe on macOS. The app in front comes from the workspace, its window's title,
//! file, web content and password fields from the accessibility tree, a Chromium browser's
//! address and private mode from AppleScript, and secure input, idle and the lock from the
//! window server. Without the Accessibility grant there is no probe, and what cannot be read
//! gates the window.

mod ax;
mod browser;
mod front;
mod input;

use std::fmt;
use std::path::PathBuf;
use std::time::Instant;

pub use self::ax::document_path;
pub use self::browser::Osascript;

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
    /// One element of an app's accessibility tree, equal to another when macOS says they
    /// are one.
    type Element: Clone + PartialEq + Send;

    /// Whether this process holds the Accessibility grant.
    fn trusted(&self) -> bool;
    fn frontmost(&self) -> Option<Frontmost>;
    fn secure_input(&self) -> bool;
    /// Seconds since the last input; `None` when it cannot be read.
    fn idle_secs(&self) -> Option<u64>;
    /// Whether the screen is locked or the session is off the console; `None` when unread.
    fn locked(&self) -> Option<bool>;
    fn focused_window(&self, pid: i32) -> Option<Self::Element>;
    /// An attribute as a string (a URL as its text); `Ok(None)` when the element has none.
    fn attribute(&self, element: &Self::Element, name: &str) -> Result<Option<String>, Unread>;
    fn children(&self, element: &Self::Element) -> Result<Vec<Self::Element>, Unread>;
}

pub struct MacProbe<M: Mac> {
    mac: M,
    script: Osascript,
    /// The window a sample reads: its app's pid, its element and the id it was given.
    window: Option<(i32, M::Element, u64)>,
    /// The last id given to a window.
    ids: u64,
}

impl MacProbe<System> {
    /// The probe for this Mac, or why there can be none.
    pub fn open() -> Result<MacProbe<impl Mac>, Unavailable> {
        ax::bound_reads();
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
        Ok(MacProbe {
            mac,
            script,
            window: None,
            ids: 0,
        })
    }

    /// The window `app` has focused, read afresh, while it is the window [`Probe::window_id`]
    /// named: another window that took the focus since is not read, which gates the sample.
    fn window(&mut self, app: &Frontmost) -> Option<M::Element> {
        let now = self.mac.focused_window(app.pid)?;
        match &self.window {
            Some((pid, named, _)) if *pid == app.pid => (*named == now).then_some(now),
            _ => {
                self.name(app.pid, now.clone());
                Some(now)
            }
        }
    }

    /// Gives `window` of `pid` the next id.
    fn name(&mut self, pid: i32, window: M::Element) -> u64 {
        self.ids += 1;
        self.window = Some((pid, window, self.ids));
        self.ids
    }

    /// Whether an element with `role` is anywhere in the window of `app`; `true` unless a
    /// walk read every element and found none.
    fn holds(&mut self, app: &Frontmost, role: &str) -> bool {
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

    /// An id for the window `app` has focused, kept while that element has the focus, so
    /// a window that changes mid-sample reads as another window.
    fn window_id(&mut self, app: &Frontmost) -> Option<u64> {
        let now = self.mac.focused_window(app.pid)?;
        if let Some((pid, named, id)) = &self.window
            && *pid == app.pid
            && *named == now
        {
            return Some(*id);
        }
        Some(self.name(app.pid, now))
    }

    fn document(&mut self, app: &Frontmost) -> Option<PathBuf> {
        let window = self.window(app)?;
        let url = self.mac.attribute(&window, ax::DOCUMENT).ok()??;
        document_path(&url)
    }
}
