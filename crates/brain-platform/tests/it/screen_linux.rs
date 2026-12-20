//! The Linux base of the screen probe: which session this is, the accessibility tree, logind,
//! and the backend that is a stub until the X11 and Wayland probes fill it. Every missing
//! source keeps capture off.

use std::collections::HashMap;
use std::ffi::OsString;
use std::os::unix::net::UnixStream;
use std::thread;

use brain_platform::screen::linux::{
    Atspi, Backend, Found, Front, LinuxProbe, Logind, Node, Role, Session, StateSet, Stub, TIMEOUT,
    Unavailable, find, holds_password, session,
};
use brain_platform::screen::{Frontmost, Privacy, Probe};
use zbus::blocking::Connection;
use zbus::blocking::connection::Builder;

fn env(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
    let vars: HashMap<String, OsString> = vars
        .iter()
        .map(|(k, v)| ((*k).to_owned(), OsString::from(v)))
        .collect();
    move |k| vars.get(k).cloned()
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
fn one_peer(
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
    let display = [
        ("XDG_SESSION_TYPE", "x11"),
        ("DISPLAY", ":0"),
        ("DBUS_SESSION_BUS_ADDRESS", nowhere.as_str()),
    ];
    assert_eq!(
        LinuxProbe::open_with(env(&display)).err(),
        Some(Unavailable::NoAccessibilityBus)
    );
    let runtime = dir.path().to_str().unwrap();
    let no_address = [("DISPLAY", ":0"), ("XDG_RUNTIME_DIR", runtime)];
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
    assert!(holds_password(&login_form(Role::PasswordText), 100));
    assert!(!holds_password(&login_form(Role::Entry), 100));

    // A node that cannot be read could be the password field.
    let mut unreadable = login_form(Role::Entry);
    unreadable.children.as_mut().unwrap()[1].role = None;
    assert!(holds_password(&unreadable, 100));
    let mut no_children = login_form(Role::Entry);
    no_children.children.as_mut().unwrap()[1].children = None;
    assert!(holds_password(&no_children, 100));

    // A window too big to walk within the budget is not known to be free of one.
    let wide = node(Role::Frame, vec![node(Role::Label, vec![]); 50]);
    assert!(!holds_password(&wide, 51));
    assert!(holds_password(&wide, 50));

    let found = find(&login_form(Role::PasswordText), 100, |n| {
        Some(n.role()? == Role::PasswordText)
    });
    assert!(matches!(found, Found::Yes(n) if n.role == Some(Role::PasswordText)));
    let none = find(&login_form(Role::Entry), 100, |n| {
        Some(n.role()? == Role::DocumentWeb)
    });
    assert!(matches!(none, Found::No));
}

/// logind's session object as a test sets it.
struct Session1 {
    locked: bool,
    idle: bool,
    idle_since: u64,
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

fn fake_logind(session: Option<Session1>) -> Connection {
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
    assert!(tree.window_of(pid).is_none());
}
