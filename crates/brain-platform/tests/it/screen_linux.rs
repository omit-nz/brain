//! The Linux base of the screen probe: which session this is, the accessibility tree, logind,
//! and a stub backend in place of the X11 and Wayland probes, which have tests of their own.
//! Every missing source keeps capture off.

use std::collections::HashMap;
use std::ffi::OsString;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use brain_platform::screen::linux::{
    Atspi, Backend, Found, Front, LinuxProbe, Logind, Node, Role, Session, State, StateSet,
    TIMEOUT, Unavailable, find, holds, holds_password, session,
};
use brain_platform::screen::{Frontmost, Privacy, Probe};
use zbus::blocking::Connection;
use zbus::blocking::connection::Builder;
use zbus::zvariant::OwnedObjectPath;

fn env(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
    let vars: HashMap<String, OsString> = vars
        .iter()
        .map(|(k, v)| ((*k).to_owned(), OsString::from(v)))
        .collect();
    move |k| vars.get(k).cloned()
}

/// A backend that reads nothing, so every window is gated.
struct Stub;

impl Backend for Stub {
    fn front(&mut self) -> Option<Front> {
        None
    }

    fn idle_secs(&self) -> Option<u64> {
        None
    }
}

#[test]
fn the_session_kind_is_read() {
    let x11 = [("XDG_SESSION_TYPE", "x11"), ("DISPLAY", ":0")];
    assert_eq!(session::kind_from(env(&x11)), Session::X11);
    let wayland = [
        ("XDG_SESSION_TYPE", "wayland"),
        ("WAYLAND_DISPLAY", "wayland-0"),
        ("DISPLAY", ":0"),
    ];
    assert_eq!(session::kind_from(env(&wayland)), Session::Wayland);
    assert_eq!(session::kind_from(env(&[])), Session::None);

    // With no session type, the display a client can reach decides, Wayland first.
    assert_eq!(
        session::kind_from(env(&[("WAYLAND_DISPLAY", "wayland-0"), ("DISPLAY", ":0")])),
        Session::Wayland
    );
    assert_eq!(session::kind_from(env(&[("DISPLAY", ":1")])), Session::X11);
    // A text console with a display forwarded to it is not a desktop.
    assert_eq!(
        session::kind_from(env(&[("XDG_SESSION_TYPE", "tty"), ("DISPLAY", "host:10")])),
        Session::None
    );
    // A session type whose display is not set is no display to read.
    assert_eq!(
        session::kind_from(env(&[("XDG_SESSION_TYPE", "x11")])),
        Session::None
    );
    assert_eq!(
        session::kind_from(env(&[("XDG_SESSION_TYPE", "wayland"), ("DISPLAY", ":0")])),
        Session::None
    );
    assert_eq!(session::kind_from(env(&[("DISPLAY", "")])), Session::None);
}

#[test]
fn no_display_keeps_capture_off() {
    let missing = LinuxProbe::open_with(env(&[])).err();
    assert_eq!(missing, Some(Unavailable::NoDisplay));
    let console = [("XDG_SESSION_TYPE", "tty"), ("DISPLAY", "host:10")];
    assert_eq!(
        LinuxProbe::open_with(env(&console)).err(),
        Some(Unavailable::NoDisplay)
    );
    assert!(Unavailable::NoDisplay.to_string().contains("display"));
}

/// A session bus of one peer, answering as the accessibility bus's launcher does.
struct A11yLauncher {
    enabled: bool,
}

#[zbus::interface(name = "org.a11y.Status")]
impl A11yLauncher {
    #[zbus(property)]
    fn is_enabled(&self) -> bool {
        self.enabled
    }
}

struct A11yBus(String);

#[zbus::interface(name = "org.a11y.Bus")]
impl A11yBus {
    fn get_address(&self) -> String {
        self.0.clone()
    }
}

/// A bus of one peer: the test's end, with the other end serving what `serve` adds to it.
#[allow(deprecated)] // `async_io_unix_stream` would need async-io named here for one call
pub(crate) fn one_peer(
    serve: impl FnOnce(Builder<'static>) -> Builder<'static> + Send + 'static,
) -> Connection {
    let (ours, theirs) = UnixStream::pair().unwrap();
    let server = thread::spawn(move || {
        let builder = Builder::unix_stream(theirs)
            .server(zbus::Guid::generate())
            .unwrap()
            .p2p();
        serve(builder).build().unwrap()
    });
    // As brain's own connections do, so a peer that never answers reads as one that can't.
    let client = Builder::unix_stream(ours)
        .p2p()
        .method_timeout(TIMEOUT)
        .build()
        .unwrap();
    // The serving end must outlive the test's calls.
    std::mem::forget(server.join().unwrap());
    client
}

fn fake_session(enabled: bool, address: &str) -> Connection {
    let launcher = A11yLauncher { enabled };
    let bus = A11yBus(address.to_owned());
    one_peer(move |b| {
        b.serve_at("/org/a11y/bus", launcher)
            .unwrap()
            .serve_at("/org/a11y/bus", bus)
            .unwrap()
    })
}

#[test]
fn no_accessibility_bus_keeps_capture_off() {
    let dir = tempfile::tempdir().unwrap();
    let nowhere = format!("unix:path={}", dir.path().join("bus").display());
    // A Wayland session, whose backend is built after the bus, so the display is not what is
    // missing: the X11 backend connects to its display before the bus is asked for.
    let display = [
        ("XDG_SESSION_TYPE", "wayland"),
        ("WAYLAND_DISPLAY", "wayland-0"),
        ("DBUS_SESSION_BUS_ADDRESS", nowhere.as_str()),
    ];
    assert_eq!(
        LinuxProbe::open_with(env(&display)).err(),
        Some(Unavailable::NoAccessibilityBus)
    );
    let runtime = dir.path().to_str().unwrap();
    let no_address = [
        ("WAYLAND_DISPLAY", "wayland-0"),
        ("XDG_RUNTIME_DIR", runtime),
    ];
    assert_eq!(
        LinuxProbe::open_with(env(&no_address)).err(),
        Some(Unavailable::NoAccessibilityBus)
    );

    // A session bus with no launcher on it.
    let empty = one_peer(|b| b);
    assert_eq!(
        Atspi::on_session(&empty).err(),
        Some(Unavailable::NoAccessibilityBus)
    );

    // A launcher whose bus cannot be reached.
    let session = fake_session(true, &nowhere);
    assert_eq!(
        Atspi::on_session(&session).err(),
        Some(Unavailable::NoAccessibilityBus)
    );

    // The desktop's accessibility switch is off: toolkits build no tree, so no password field
    // could be seen.
    let session = fake_session(false, &nowhere);
    assert_eq!(
        Atspi::on_session(&session).err(),
        Some(Unavailable::AccessibilityOff)
    );
    for why in [
        Unavailable::NoAccessibilityBus,
        Unavailable::AccessibilityOff,
    ] {
        assert!(why.to_string().contains("accessibility"), "{why}");
    }
}

/// A made-up accessibility tree: each node a role, its states and its children, or unreadable.
#[derive(Clone, Debug)]
struct Fake {
    role: Option<Role>,
    states: StateSet,
    children: Option<Vec<Fake>>,
}

fn node(role: Role, children: Vec<Fake>) -> Fake {
    Fake {
        role: Some(role),
        states: StateSet::empty(),
        children: Some(children),
    }
}

impl Node for Fake {
    fn role(&self) -> Option<Role> {
        self.role
    }
    fn states(&self) -> Option<StateSet> {
        Some(self.states)
    }
    fn children(&self) -> Option<Vec<Fake>> {
        self.children.clone()
    }
}

fn login_form(field: Role) -> Fake {
    node(
        Role::Frame,
        vec![
            node(Role::Label, vec![]),
            node(
                Role::Panel,
                vec![
                    node(Role::Entry, vec![]),
                    node(Role::Panel, vec![node(field, vec![])]),
                ],
            ),
            node(Role::Button, vec![]),
        ],
    )
}

#[test]
fn an_atspi_password_text_role_gates() {
    // Unfocused and deep in the window, a password field still gates it.
    assert!(holds_password(
        &login_form(Role::PasswordText),
        100,
        later()
    ));
    assert!(!holds_password(&login_form(Role::Entry), 100, later()));

    // A node that cannot be read could be the password field.
    let mut unreadable = login_form(Role::Entry);
    unreadable.children.as_mut().unwrap()[1].role = None;
    assert!(holds_password(&unreadable, 100, later()));
    let mut no_children = login_form(Role::Entry);
    no_children.children.as_mut().unwrap()[1].children = None;
    assert!(holds_password(&no_children, 100, later()));

    // A window too big to walk within the budget is not known to be free of one.
    let wide = node(Role::Frame, vec![node(Role::Label, vec![]); 50]);
    assert!(!holds_password(&wide, 51, later()));
    assert!(holds_password(&wide, 50, later()));

    let found = find(&login_form(Role::PasswordText), 100, later(), |n| {
        Some(n.role()? == Role::PasswordText)
    });
    assert!(matches!(found, Found::Yes(n) if n.role == Some(Role::PasswordText)));
    let none = find(&login_form(Role::Entry), 100, later(), |n| {
        Some(n.role()? == Role::DocumentWeb)
    });
    assert!(matches!(none, Found::No));

    // A walk past its deadline is not known to be free of one, though every node it read
    // answered.
    let past = Instant::now();
    thread::sleep(Duration::from_millis(1));
    assert!(holds_password(&login_form(Role::Entry), 100, past));
    assert!(!holds(
        &login_form(Role::Entry),
        100,
        later(),
        Role::DocumentWeb
    ));
    assert!(holds(
        &login_form(Role::Entry),
        100,
        past,
        Role::DocumentWeb
    ));
}

/// A deadline no test walk reaches.
fn later() -> Instant {
    Instant::now() + Duration::from_secs(60)
}

/// logind's session object as a test sets it.
pub(crate) struct Session1 {
    pub(crate) locked: bool,
    pub(crate) idle: bool,
    pub(crate) idle_since: u64,
}

#[zbus::interface(name = "org.freedesktop.login1.Session")]
impl Session1 {
    #[zbus(property)]
    fn locked_hint(&self) -> bool {
        self.locked
    }
    #[zbus(property)]
    fn idle_hint(&self) -> bool {
        self.idle
    }
    #[zbus(property)]
    fn idle_since_hint(&self) -> u64 {
        self.idle_since
    }
}

pub(crate) fn fake_logind(session: Option<Session1>) -> Connection {
    one_peer(move |b| match session {
        Some(s) => b
            .serve_at("/org/freedesktop/login1/session/auto", s)
            .unwrap(),
        None => b,
    })
}

#[test]
fn lock_is_read_from_logind() {
    let now = jiff::Timestamp::from_second(1_000_000).unwrap();
    let since = 1_000_000_000_000 - 90_000_000;

    let open = Logind::on(&fake_logind(Some(Session1 {
        locked: false,
        idle: false,
        idle_since: 0,
    })));
    assert!(!open.locked());
    assert_eq!(open.idle_secs(now), Some(0));

    let locked = Logind::on(&fake_logind(Some(Session1 {
        locked: true,
        idle: true,
        idle_since: since,
    })));
    assert!(locked.locked());
    assert_eq!(locked.idle_secs(now), Some(90));

    // A logind that cannot answer for this session reads as locked, and as no idle signal.
    let silent = Logind::on(&fake_logind(None));
    assert!(silent.locked());
    assert_eq!(silent.idle_secs(now), None);

    // With no logind at all, the probe reads the screen as locked.
    let probe = LinuxProbe::new(Box::new(Stub), None, None);
    assert!(probe.screen_locked());
    let probe = LinuxProbe::new(Box::new(Stub), None, Some(open));
    assert!(!probe.screen_locked());
    assert!(Unavailable::NoLogind.to_string().contains("logind"));
}

/// A backend that always has one window in front.
struct Showing(Frontmost);

impl Backend for Showing {
    fn front(&mut self) -> Option<Front> {
        Some(Front {
            app: self.0.clone(),
            window_id: Some(4),
            title: Some("A page".into()),
        })
    }
    fn idle_secs(&self) -> Option<u64> {
        Some(3)
    }
}

fn app(id: &str) -> Frontmost {
    Frontmost {
        bundle_id: id.into(),
        name: id.into(),
        pid: 41,
    }
}

#[test]
fn a_browser_is_gated_until_its_privacy_is_known() {
    for browser in ["firefox", "google-chrome", "org.chromium.Chromium"] {
        let mut probe = LinuxProbe::new(Box::new(Showing(app(browser))), None, None);
        let front = probe.frontmost().unwrap();
        assert_eq!(probe.privacy(&front), Privacy::Unknown, "{browser}");
    }
    let mut probe = LinuxProbe::new(Box::new(Showing(app("code"))), None, None);
    let front = probe.frontmost().unwrap();
    assert_eq!(probe.privacy(&front), Privacy::Normal);
    assert_eq!(probe.window_title(&front).as_deref(), Some("A page"));
    assert_eq!(probe.window_id(&front), Some(4));
    assert_eq!(probe.idle_secs(), 3);
    // With no accessibility tree behind it, nothing in the window is known to be safe.
    assert!(probe.password_present(&front));
    assert!(probe.web_area(&front));
    assert_eq!(probe.browser_url(&front), None);
    // The title and window id belong to the window read last, not to another app.
    let other = app("other");
    assert_eq!(probe.window_title(&other), None);
    assert_eq!(probe.window_id(&other), None);
}

#[test]
fn a_stub_backend_gates_every_window() {
    let mut stub = Stub;
    assert_eq!(stub.front(), None);
    assert_eq!(stub.idle_secs(), None);

    let mut probe = LinuxProbe::new(Box::new(Stub), None, None);
    assert_eq!(probe.frontmost(), None);
    // No idle signal reads as idle for ever, and no lock signal as locked.
    assert_eq!(probe.idle_secs(), u64::MAX);
    assert!(probe.screen_locked());
    assert!(!probe.secure_input());
    let editor = app("code");
    assert_eq!(probe.window_title(&editor), None);
    assert_eq!(probe.window_id(&editor), None);
    assert!(probe.password_present(&editor));
    assert!(probe.web_area(&editor));
    assert_eq!(probe.browser_url(&editor), None);
    assert_eq!(probe.document(&editor), None);
}

/// On a desktop's session bus, which CI starts and names in `BRAIN_SCREEN_DESKTOP`, the
/// accessibility launcher is reached and its tree read; elsewhere there is no bus to read.
#[test]
fn a_desktop_accessibility_bus_is_read() {
    if std::env::var_os("BRAIN_SCREEN_DESKTOP").is_none() {
        return;
    }
    let session = zbus::blocking::Connection::session().unwrap();
    let tree = Atspi::on_session(&session).unwrap();
    // No app runs as this test's process, so it has no window to read.
    let pid = i32::try_from(std::process::id()).unwrap();
    assert!(tree.window_of(pid, later()).is_none());
}

/// One node of an app's tree as the fake accessibility bus serves it.
struct Served {
    role: Role,
    states: StateSet,
    name: String,
    children: Vec<(String, OwnedObjectPath)>,
    /// How long each read of the children takes, as a slow app's would.
    slow: Duration,
    /// Counts the reads of the children.
    reads: Arc<AtomicUsize>,
}

#[zbus::interface(name = "org.a11y.atspi.Accessible")]
impl Served {
    fn get_role(&self) -> Role {
        self.role
    }
    fn get_state(&self) -> StateSet {
        self.states
    }
    fn get_children(&self) -> Vec<(String, OwnedObjectPath)> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        thread::sleep(self.slow);
        self.children.clone()
    }
    #[zbus(property)]
    fn name(&self) -> String {
        self.name.clone()
    }
}

/// A web page's document, naming its address as Firefox does.
struct Page(String);

#[zbus::interface(name = "org.a11y.atspi.Document")]
impl Page {
    fn get_attribute_value(&self, name: String) -> zbus::fdo::Result<String> {
        match name.as_str() {
            "DocURL" => Ok(self.0.clone()),
            _ => Err(zbus::fdo::Error::InvalidArgs(name)),
        }
    }
}

/// The bus daemon, as far as it names the process behind a connection.
struct Daemon;

#[zbus::interface(name = "org.freedesktop.DBus")]
impl Daemon {
    #[zbus(name = "GetConnectionUnixProcessID")]
    fn get_connection_unix_process_id(&self, name: String) -> zbus::fdo::Result<u32> {
        match name.as_str() {
            APP => Ok(41),
            EDITOR => Ok(42),
            _ => Err(zbus::fdo::Error::NameHasNoOwner(name)),
        }
    }
}

const APP: &str = ":1.7";
/// A second app, whose nodes' paths start `/editor`.
const EDITOR: &str = ":1.8";
pub(crate) const URL: &str = "https://example.org/login";

/// A tree to serve: each node's path, role, states, name and children's paths.
pub(crate) type Tree = Vec<(
    &'static str,
    Role,
    StateSet,
    &'static str,
    Vec<&'static str>,
)>;

/// One app with a window in the back and an active window showing a web page with a
/// password field on it, when `field` is that role.
pub(crate) fn login_page(field: Role) -> Tree {
    let none = StateSet::empty;
    vec![
        ("/root", Role::DesktopFrame, none(), "", vec!["/app"]),
        (
            "/app",
            Role::Application,
            none(),
            "Browser",
            vec!["/app/back", "/app/front"],
        ),
        ("/app/back", Role::Frame, none(), "Elsewhere", vec![]),
        (
            "/app/front",
            Role::Frame,
            State::Active.into(),
            "Log in",
            vec!["/app/front/page"],
        ),
        (
            "/app/front/page",
            Role::DocumentWeb,
            State::Showing.into(),
            "",
            vec!["/app/front/page/field"],
        ),
        ("/app/front/page/field", field, none(), "", vec![]),
    ]
}

/// The browser of [`login_page`] with a plain field, and an editor whose active window holds a
/// password field.
fn two_apps() -> Tree {
    let mut tree = login_page(Role::Entry);
    tree[0].4.push("/editor");
    let none = StateSet::empty;
    tree.extend([
        (
            "/editor",
            Role::Application,
            none(),
            "Editor",
            vec!["/editor/front"],
        ),
        (
            "/editor/front",
            Role::Frame,
            State::Active.into(),
            "Unlock",
            vec!["/editor/front/field"],
        ),
        (
            "/editor/front/field",
            Role::PasswordText,
            none(),
            "",
            vec![],
        ),
    ]);
    tree
}

/// How often the fake accessibility bus was asked for children.
pub(crate) struct Reads {
    /// Of the registry: once each time an app's window is looked up.
    apps: Arc<AtomicUsize>,
    /// Of every other node.
    nodes: Arc<AtomicUsize>,
}

/// The accessibility bus of the apps that serve `tree`, each read of a node's children taking
/// `slow`, and how often children were read.
pub(crate) fn fake_tree(tree: Tree, slow: Duration) -> (Atspi, Reads) {
    let reads = Reads {
        apps: Arc::default(),
        nodes: Arc::default(),
    };
    let (apps, nodes) = (reads.apps.clone(), reads.nodes.clone());
    let bus = one_peer(move |mut b| {
        for (path, role, states, name, children) in tree {
            let root = path == "/root";
            let served = Served {
                role,
                states,
                name: name.to_owned(),
                children: children
                    .into_iter()
                    .map(|c| {
                        let owner = if c.starts_with("/editor") {
                            EDITOR
                        } else {
                            APP
                        };
                        (owner.to_owned(), OwnedObjectPath::try_from(c).unwrap())
                    })
                    .collect(),
                slow: if root { Duration::ZERO } else { slow },
                reads: if root { apps.clone() } else { nodes.clone() },
            };
            let at = if root {
                "/org/a11y/atspi/accessible/root"
            } else {
                path
            };
            b = b.serve_at(at, served).unwrap();
            if role == Role::DocumentWeb {
                b = b.serve_at(at, Page(URL.to_owned())).unwrap();
            }
        }
        b.serve_at("/org/freedesktop/DBus", Daemon).unwrap()
    });
    (Atspi::on(&bus), reads)
}

#[test]
fn a_served_tree_is_walked() {
    let (tree, _) = fake_tree(login_page(Role::PasswordText), Duration::ZERO);
    let window = tree
        .window_of(41, later())
        .expect("the app's active window");
    assert_eq!(window.pid, 41);
    assert_eq!(window.app_name.as_deref(), Some("Browser"));
    assert_eq!(window.title.as_deref(), Some("Log in"));
    assert!(tree.web_area(&window));
    assert!(tree.password_present(&window));
    assert_eq!(tree.address(&window).as_deref(), Some(URL));
    assert!(tree.window_of(42, later()).is_none());
    let active = tree.active_window(later()).expect("the one active window");
    assert_eq!(active.id, window.id);

    // The same page with a plain field: the walk reads every node and finds no password field.
    let (tree, _) = fake_tree(login_page(Role::Entry), Duration::ZERO);
    let window = tree.window_of(41, later()).unwrap();
    assert!(!tree.password_present(&window));
    assert!(tree.web_area(&window));

    // A window with no web page in it.
    let mut plain = login_page(Role::Entry);
    plain[4].1 = Role::Panel;
    let (tree, _) = fake_tree(plain, Duration::ZERO);
    let window = tree.window_of(41, later()).unwrap();
    assert!(!tree.web_area(&window));
    assert_eq!(tree.address(&window), None);
}

#[test]
fn a_sample_reads_the_window_once() {
    let (tree, reads) = fake_tree(login_page(Role::Entry), Duration::ZERO);
    let browser = Frontmost {
        bundle_id: "firefox".into(),
        name: "Browser".into(),
        pid: 41,
    };
    let mut probe = LinuxProbe::new(Box::new(Showing(browser)), Some(tree), None);
    for sample in 1..=2 {
        let front = probe.frontmost().unwrap();
        assert!(probe.web_area(&front));
        assert!(!probe.password_present(&front));
        assert_eq!(probe.browser_url(&front).as_deref(), Some(URL));
        assert_eq!(reads.apps.load(Ordering::SeqCst), sample, "sample {sample}");
    }
}

#[test]
fn each_app_in_a_sample_reads_its_own_window() {
    let (tree, reads) = fake_tree(two_apps(), Duration::ZERO);
    let browser = Frontmost {
        bundle_id: "firefox".into(),
        name: "Browser".into(),
        pid: 41,
    };
    let editor = Frontmost {
        bundle_id: "code".into(),
        name: "Editor".into(),
        pid: 42,
    };
    let mut probe = LinuxProbe::new(Box::new(Showing(browser)), Some(tree), None);
    let front = probe.frontmost().unwrap();
    assert!(probe.web_area(&front));
    // With no frontmost() between, a question about another app reads that app's window, not
    // the one the probe holds: the editor's password field gates it.
    assert!(probe.password_present(&editor));
    assert!(!probe.web_area(&editor));
    assert_eq!(reads.apps.load(Ordering::SeqCst), 2);
}

#[test]
fn a_slow_lookup_gates_within_the_deadline() {
    // Each read of a node's children takes longer than the whole deadline, so the lookup is
    // past it once it has read the app's windows.
    let (tree, _) = fake_tree(login_page(Role::Entry), Duration::from_millis(50));
    let until = Instant::now() + Duration::from_millis(20);
    assert!(tree.window_of(41, until).is_none());
    assert!(tree.active_window(until).is_none());
    assert!(tree.window_of(41, later()).is_some());
}

#[test]
fn a_window_is_walked_within_its_lookup_deadline() {
    // The lookup's deadline covers the walks of the window it found: past it, each is gated.
    let (tree, _) = fake_tree(login_page(Role::Entry), Duration::ZERO);
    let until = Instant::now() + Duration::from_secs(1);
    let window = tree
        .window_of(41, until)
        .expect("found well before the deadline");
    thread::sleep(until.saturating_duration_since(Instant::now()) + Duration::from_millis(1));
    assert!(tree.password_present(&window));
    assert_eq!(tree.address(&window), None);
    let plain = tree.window_of(41, later()).unwrap();
    assert!(!tree.password_present(&plain));
}

#[test]
fn a_slow_app_gates_its_window_within_a_deadline() {
    // Every node answers inside the call timeout, but a walk of them all would take a second.
    let mut deep = login_page(Role::Entry);
    let chain: Vec<&'static str> = (0..20)
        .map(|i| &*Box::leak(format!("/app/front/page/deep{i}").into_boxed_str()))
        .collect();
    deep[4].4 = vec![chain[0]];
    for (i, path) in chain.iter().enumerate() {
        let next = chain.get(i + 1).map(|n| vec![*n]).unwrap_or_default();
        deep.push((path, Role::Panel, StateSet::empty(), "", next));
    }
    let (tree, reads) = fake_tree(deep, Duration::from_millis(50));
    let window = tree.window_of(41, later()).unwrap();
    let before = reads.nodes.load(Ordering::SeqCst);
    let until = Instant::now() + Duration::from_millis(100);
    let found = find(window.node(), 2000, until, |n| {
        Some(n.role()? == Role::PasswordText)
    });
    // The walk stops at the deadline, well short of the chain, and cannot say there is none.
    let read = reads.nodes.load(Ordering::SeqCst) - before;
    assert!(read < chain.len(), "{read} of {} nodes read", chain.len());
    assert!(matches!(found, Found::Unknown));
}
