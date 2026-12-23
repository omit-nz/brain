//! The screen probe on macOS. The app in front, and its window's title, file, web content
//! and password fields, come from the accessibility tree, a Chromium browser's
//! address and private mode from AppleScript, and secure input, idle and the lock from the
//! window server. Without the Accessibility grant there is no probe, and what cannot be read
//! gates the window.

mod ax;
mod browser;
mod front;
mod input;
#[cfg(test)]
mod system_tests;

use std::cell::Cell;
use std::fmt;
use std::path::PathBuf;
use std::time::Instant;

pub use self::ax::document_path;
pub use self::browser::Osascript;

use self::ax::{BUDGET, Found, WALK, find};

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

/// A web engine an app carries in its bundle. Like a Chromium browser, it builds a window's
/// tree only once something asks for it, and then in the background.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Embedded {
    /// Electron, which builds its trees once `AXManualAccessibility` is set on the app.
    Electron,
    /// Chromium under another name: the Chromium Embedded Framework, nw.js or Qt WebEngine.
    Chromium,
    /// A whole Chromium browser, or the shim an installed web app of one runs as.
    Browser,
}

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
    /// The web engine the bundle of app `pid` carries, if any.
    fn embedded_web(&self, pid: i32) -> Result<Option<Embedded>, Unread>;
    /// Asks Electron app `pid` to build its windows' trees.
    fn ask_for_tree(&self, pid: i32);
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
    /// Samples begun, counted where every sample begins.
    samples: Cell<u64>,
    /// The web host window last asked for a password field, by id, and the sample of its
    /// latest ask.
    asked: Option<(u64, u64)>,
}

impl MacProbe<front::System> {
    /// The probe for this Mac, or why there can be none.
    pub fn open() -> Result<MacProbe<impl Mac>, Unavailable> {
        ax::bound_reads();
        let var = |name: &str| std::env::var_os(name);
        MacProbe::with(front::System, Osascript::from_var(var))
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
            samples: Cell::new(0),
            asked: None,
        })
    }

    /// The window `app` has focused, read afresh, while it is the window [`Probe::window_id`]
    /// named, with its id: another window that took the focus since is not read, which gates
    /// the sample.
    fn window(&mut self, app: &Frontmost) -> Option<(M::Element, u64)> {
        let now = self.mac.focused_window(app.pid)?;
        match &self.window {
            Some((pid, named, id)) if *pid == app.pid => (*named == now).then_some((now, *id)),
            _ => {
                let id = self.name(app.pid, now.clone());
                Some((now, id))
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
        let Some((window, _)) = self.window(app) else {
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

impl<M: Mac> MacProbe<M> {
    /// Whether `app` builds its windows' trees only once asked: a catalogued Chromium browser,
    /// an app that carries a web engine, or one whose bundle could not be read.
    fn web_host(&self, app: &Frontmost) -> bool {
        kind(app) == Some(AppKind::Browser(Engine::Chromium))
            || self.mac.embedded_web(app.pid) != Ok(None)
    }

    /// Whether a web host's window may hold a password field. Its tree may be partial, so a
    /// walk that finds none counts only once it saw the web content and the window's latest
    /// ask was on an earlier sample. An Electron app is asked to build its tree at the first ask,
    /// and again on each later sample that sees no web area.
    /// An app whose bundle could not be read may carry any engine, so it always gates.
    fn web_password(&mut self, app: &Frontmost) -> bool {
        let (Ok(engine), Some((window, id))) = (self.mac.embedded_web(app.pid), self.window(app))
        else {
            return true;
        };
        let sample = self.samples.get();
        let earlier = match self.asked {
            Some((asked, at)) if asked == id => at < sample,
            _ => {
                self.asked = Some((id, sample));
                if engine == Some(Embedded::Electron) {
                    self.mac.ask_for_tree(app.pid);
                }
                false
            }
        };
        // Chromium opens each frame with a placeholder, a web area with nothing under it, so
        // the tree counts as built only when every web area has content and one was seen.
        let (web, empty) = (Cell::new(false), Cell::new(false));
        let found = find(&self.mac, &window, BUDGET, Instant::now() + WALK, |e| {
            let roles = ax::roles(&self.mac, e)?;
            let has = |role| ax::has(&roles, role);
            if has(ax::WEB_AREA) && self.mac.children(e)?.is_empty() {
                empty.set(true);
            }
            web.set(web.get() || has(ax::WEB_AREA));
            // On a later sample an empty web area gates whatever follows, so the walk stops.
            Ok(has(ax::SECURE_TEXT_FIELD) || (earlier && empty.get()))
        });
        // An ask the app did not act on is made again, not latched for the window, and the
        // tree it builds waits a sample from this ask. Its answer is not read: an older
        // Electron answers an error from a set that works.
        if earlier && !web.get() && engine == Some(Embedded::Electron) {
            self.asked = Some((id, sample));
            self.mac.ask_for_tree(app.pid);
        }
        !(matches!(found, Found::No) && web.get() && !empty.get() && earlier)
    }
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

    /// Stage 1 of every read asks this first, so it also counts the samples.
    fn screen_locked(&self) -> bool {
        self.samples.set(self.samples.get() + 1);
        self.mac.locked().unwrap_or(true)
    }

    /// Chromium browsers say whether the front window is incognito; no other browser on
    /// macOS is known yet to say whether a window is private. A Chromium browser known only
    /// by its bundle is not asked, so its windows gate until it is catalogued.
    fn privacy(&mut self, app: &Frontmost) -> Privacy {
        match kind(app) {
            Some(AppKind::Browser(Engine::Chromium)) => self.script.mode(&app.bundle_id),
            Some(AppKind::Browser(Engine::Other)) => Privacy::Unknown,
            _ if self.mac.embedded_web(app.pid) == Ok(Some(Embedded::Browser)) => Privacy::Unknown,
            _ => Privacy::Normal,
        }
    }

    /// A web host's window is taken to show web content, whatever its tree holds yet.
    fn web_area(&mut self, app: &Frontmost) -> bool {
        self.web_host(app) || self.holds(app, ax::WEB_AREA)
    }

    fn window_title(&mut self, app: &Frontmost) -> Option<String> {
        let (window, _) = self.window(app)?;
        self.mac.attribute(&window, ax::TITLE).ok().flatten()
    }

    /// A Chromium browser's address by AppleScript, any other browser's from the web area in
    /// its window; an app that is no browser has none.
    fn browser_url(&mut self, app: &Frontmost) -> Option<String> {
        match kind(app)? {
            AppKind::Browser(Engine::Chromium) => self.script.address(&app.bundle_id),
            AppKind::Browser(Engine::Other) => {
                let (window, _) = self.window(app)?;
                ax::address(&self.mac, &window, Instant::now() + WALK)
            }
            _ => None,
        }
    }

    fn password_present(&mut self, app: &Frontmost) -> bool {
        if self.web_host(app) {
            return self.web_password(app);
        }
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
        let (window, _) = self.window(app)?;
        let url = self.mac.attribute(&window, ax::DOCUMENT).ok()??;
        document_path(&url)
    }
}
