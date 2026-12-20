//! The accessibility tree (AT-SPI): its bus, the active window of an app, and what a walk of
//! that window finds. A walk reads roles and states, never what a node says; the only text read
//! outside a walk is the app's name, the active window's title and the address of a web page the
//! window shows.

use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant};

use atspi::{Role, State, StateSet};
use zbus::Message;
use zbus::blocking::Connection;
use zbus::blocking::connection::Builder;
use zbus::names::OwnedBusName;
use zbus::zvariant::{DynamicType, OwnedObjectPath};

use super::{Unavailable, property};

/// How long one call to an app may take before its answer counts as unreadable.
pub const TIMEOUT: Duration = Duration::from_millis(500);
/// The most nodes one walk reads; a bigger window is not known to be free of what is sought.
const BUDGET: usize = 2000;
/// The longest a sample may spend on an app's window, finding it and walking it: an app that
/// answers each call in time but slowly would otherwise hold a sample for as long as its tree is
/// big. Checked between calls, so a sample can run past it by one call's timeout.
pub const WALK: Duration = Duration::from_millis(1500);
const REGISTRY: &str = "org.a11y.atspi.Registry";
const ROOT: &str = "/org/a11y/atspi/accessible/root";
const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const LAUNCHER: &str = "org.a11y.Bus";
const LAUNCHER_PATH: &str = "/org/a11y/bus";

/// One node of an accessibility tree, as a walk reads it. `None` is an answer that could not
/// be read.
pub trait Node: Sized + Clone {
    fn role(&self) -> Option<Role>;
    fn states(&self) -> Option<StateSet>;
    fn children(&self) -> Option<Vec<Self>>;
}

pub enum Found<N> {
    Yes(N),
    No,
    /// A node could not be read, or the walk ran past its budget or its deadline.
    Unknown,
}

/// The first node under `root`, itself included and nearest first, that `want` is true of,
/// reading at most `budget` nodes and starting none after `until`. `want` answers `None` when
/// it cannot read a node.
pub fn find<N: Node>(
    root: &N,
    budget: usize,
    until: Instant,
    want: impl Fn(&N) -> Option<bool>,
) -> Found<N> {
    let mut queue = VecDeque::from([root.clone()]);
    let mut read = 0;
    while let Some(node) = queue.pop_front() {
        read += 1;
        if read > budget || Instant::now() > until {
            return Found::Unknown;
        }
        match want(&node) {
            None => return Found::Unknown,
            Some(true) => return Found::Yes(node),
            Some(false) => {}
        }
        match node.children() {
            Some(children) => queue.extend(children),
            None => return Found::Unknown,
        }
    }
    Found::No
}

/// Whether a node of `role` is anywhere under `root`; `true` unless a walk of at most `budget`
/// nodes, ending by `until`, read every node and found none.
pub fn holds<N: Node>(root: &N, budget: usize, until: Instant, role: Role) -> bool {
    let found = find(root, budget, until, |n| Some(n.role()? == role));
    !matches!(found, Found::No)
}

/// Whether a password field is anywhere under `root`, focused or not; `true` unless a walk of
/// at most `budget` nodes, ending by `until`, read every node and found none.
pub fn holds_password<N: Node>(root: &N, budget: usize, until: Instant) -> bool {
    holds(root, budget, until, Role::PasswordText)
}

/// `Some` until `until` has passed, so a lookup can stop with `?` once it has.
fn by(until: Instant) -> Option<()> {
    (Instant::now() <= until).then_some(())
}

/// A node in an app over the accessibility bus.
#[derive(Clone)]
pub struct Remote {
    bus: Connection,
    app: OwnedBusName,
    path: OwnedObjectPath,
}

impl Remote {
    fn call<B>(&self, interface: &str, method: &str, body: &B) -> Option<Message>
    where
        B: serde::Serialize + DynamicType,
    {
        let app = Some(self.app.as_ref());
        let path = self.path.as_ref();
        let reply = self
            .bus
            .call_method(app, path, Some(interface), method, body);
        reply.ok()
    }

    fn name(&self) -> Option<String> {
        let name = property(
            &self.bus,
            self.app.as_str(),
            self.path.as_str(),
            ACCESSIBLE,
            "Name",
        );
        String::try_from(name?).ok()
    }
}

impl Node for Remote {
    fn role(&self) -> Option<Role> {
        self.call(ACCESSIBLE, "GetRole", &())?
            .body()
            .deserialize()
            .ok()
    }

    fn states(&self) -> Option<StateSet> {
        self.call(ACCESSIBLE, "GetState", &())?
            .body()
            .deserialize()
            .ok()
    }

    fn children(&self) -> Option<Vec<Remote>> {
        let reply = self.call(ACCESSIBLE, "GetChildren", &())?;
        let children: Vec<(String, OwnedObjectPath)> = reply.body().deserialize().ok()?;
        children
            .into_iter()
            .map(|(app, path)| {
                Some(Remote {
                    bus: self.bus.clone(),
                    // A child with no name is a null reference: unreadable, not absent.
                    app: OwnedBusName::try_from(app).ok()?,
                    path,
                })
            })
            .collect()
    }
}

/// The active window of an app.
pub struct Window {
    pub pid: i32,
    pub app_name: Option<String>,
    pub title: Option<String>,
    /// Tells this window from another for as long as both live.
    pub id: u64,
    node: Remote,
    /// When the sample that read this window stops reading it.
    until: Instant,
}

impl Window {
    /// The window's own node, where a walk of it starts.
    pub fn node(&self) -> &Remote {
        &self.node
    }
}

/// A connection to the accessibility bus.
#[derive(Clone)]
pub struct Atspi {
    bus: Connection,
}

impl Atspi {
    /// The accessibility bus that `session`'s launcher names, once the desktop's accessibility
    /// switch is on: with it off, toolkits build no tree to read.
    pub fn on_session(session: &Connection) -> Result<Atspi, Unavailable> {
        let enabled = property(
            session,
            LAUNCHER,
            LAUNCHER_PATH,
            "org.a11y.Status",
            "IsEnabled",
        )
        .and_then(|on| bool::try_from(on).ok())
        .ok_or(Unavailable::NoAccessibilityBus)?;
        if !enabled {
            return Err(Unavailable::AccessibilityOff);
        }
        let address: String = session
            .call_method(
                Some(LAUNCHER),
                LAUNCHER_PATH,
                Some(LAUNCHER),
                "GetAddress",
                &(),
            )
            .ok()
            .and_then(|reply| reply.body().deserialize().ok())
            .ok_or(Unavailable::NoAccessibilityBus)?;
        let bus = Builder::address(address.as_str())
            .and_then(|b| b.method_timeout(TIMEOUT).build())
            .map_err(|_| Unavailable::NoAccessibilityBus)?;
        Ok(Atspi { bus })
    }

    /// The accessibility tree on `bus`, a connection to the accessibility bus itself. Nothing
    /// is asked until a window is read.
    pub fn on(bus: &Connection) -> Atspi {
        Atspi { bus: bus.clone() }
    }

    fn apps(&self) -> Option<Vec<Remote>> {
        let root = Remote {
            bus: self.bus.clone(),
            app: OwnedBusName::try_from(REGISTRY).ok()?,
            path: OwnedObjectPath::try_from(ROOT).ok()?,
        };
        root.children()
    }

    fn pid(&self, app: &Remote) -> Option<i32> {
        let dbus = "org.freedesktop.DBus";
        let pid: u32 = self
            .bus
            .call_method(
                Some(dbus),
                "/org/freedesktop/DBus",
                Some(dbus),
                "GetConnectionUnixProcessID",
                &app.app.as_str(),
            )
            .ok()?
            .body()
            .deserialize()
            .ok()?;
        i32::try_from(pid).ok()
    }

    /// The window of `app` that is active, read by `until`.
    fn active(&self, app: Remote, pid: i32, until: Instant) -> Option<Window> {
        let mut node = None;
        for window in app.children()? {
            by(until)?;
            if window.states().is_some_and(|s| s.contains(State::Active)) {
                node = Some(window);
                break;
            }
        }
        let node = node?;
        by(until)?;
        let app_name = app.name();
        by(until)?;
        let title = node.name();
        let mut id = DefaultHasher::new();
        (node.app.as_str(), node.path.as_str()).hash(&mut id);
        Some(Window {
            pid,
            app_name,
            title,
            id: id.finish(),
            node,
            until,
        })
    }

    /// The active window of the app whose process is `pid`, found by `until`; the walks of it
    /// end by `until` too.
    pub fn window_of(&self, pid: i32, until: Instant) -> Option<Window> {
        by(until)?;
        for app in self.apps()? {
            by(until)?;
            if self.pid(&app) == Some(pid)
                && let Some(window) = self.active(app, pid, until)
            {
                return Some(window);
            }
        }
        None
    }

    /// The active window of whichever app has one, found by `until`; the walks of it end by
    /// `until` too.
    pub fn active_window(&self, until: Instant) -> Option<Window> {
        by(until)?;
        for app in self.apps()? {
            by(until)?;
            let Some(pid) = self.pid(&app) else {
                continue;
            };
            if let Some(window) = self.active(app, pid, until) {
                return Some(window);
            }
        }
        None
    }

    /// Whether a password field is anywhere in `window`; `true` when that can't be told.
    pub fn password_present(&self, window: &Window) -> bool {
        holds_password(&window.node, BUDGET, window.until)
    }

    /// Whether `window` shows web content; `true` when that can't be told.
    pub fn web_area(&self, window: &Window) -> bool {
        holds(&window.node, BUDGET, window.until, Role::DocumentWeb)
    }

    /// The address of the page `window` shows, as its document names it.
    pub fn address(&self, window: &Window) -> Option<String> {
        let shown = |n: &Remote| {
            Some(n.role()? == Role::DocumentWeb && n.states()?.contains(State::Showing))
        };
        let Found::Yes(page) = find(&window.node, BUDGET, window.until, shown) else {
            return None;
        };
        // Firefox names it `DocURL`, Chromium and WebKit `URI`.
        ["DocURL", "URI"]
            .into_iter()
            .filter_map(|name| page.call("org.a11y.atspi.Document", "GetAttributeValue", &name))
            .filter_map(|reply| reply.body().deserialize::<String>().ok())
            .find(|url| !url.is_empty())
    }
}
