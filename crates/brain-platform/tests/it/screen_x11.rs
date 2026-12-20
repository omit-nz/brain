//! The X11 backend of the screen probe. The tests that need a server run under the Xvfb that
//! CI starts and names in `BRAIN_SCREEN_DESKTOP`; no window manager runs there, so each test
//! makes its own window and sets the root's active window itself, as a window manager would.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::thread;
use std::time::{Duration, Instant};

use brain_platform::screen::linux::{Backend, LinuxProbe, TIMEOUT, Unavailable, X11};
use brain_platform::screen::{Frontmost, Probe};
use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{
    AtomEnum, ConnectionExt as _, CreateWindowAux, PropMode, ScreenSaver, Window, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

fn env(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
    let vars: HashMap<String, OsString> = vars
        .iter()
        .map(|(k, v)| ((*k).to_owned(), OsString::from(v)))
        .collect();
    move |k| vars.get(k).cloned()
}

/// A display nothing listens on.
const NOWHERE: &str = ":87";

#[test]
fn an_unreachable_x11_display_keeps_capture_off() {
    assert!(X11::connect(OsStr::new(NOWHERE)).is_none());
    assert!(X11::connect(OsStr::new("not a display")).is_none());
    let x11 = [("XDG_SESSION_TYPE", "x11"), ("DISPLAY", NOWHERE)];
    assert_eq!(
        LinuxProbe::open_with(env(&x11)).err(),
        Some(Unavailable::NoDisplay)
    );
}

/// The display CI's Xvfb is on, or `None` where no X11 desktop runs.
fn desktop() -> Option<OsString> {
    if std::env::var_os("BRAIN_SCREEN_DESKTOP")? != "x11" {
        return None;
    }
    std::env::var_os("DISPLAY")
}

/// A connection of the test's own, standing in for an app and the window manager. The tests
/// share one server and its root window, so one holds it at a time, across test processes.
struct Desk {
    conn: RustConnection,
    root: Window,
    _turn: File,
}

impl Desk {
    fn open() -> Desk {
        let turn = File::create(std::env::temp_dir().join("brain-screen-x11.lock")).unwrap();
        turn.lock().unwrap();
        // Xvfb starts over when its last client leaves, and refuses a client while it does.
        let mut tries = 0;
        let (conn, screen) = loop {
            match RustConnection::connect(None) {
                Ok(connected) => break connected,
                Err(e) if tries < 20 => {
                    tries += 1;
                    eprintln!("{e}");
                    thread::sleep(Duration::from_millis(100));
                }
                Err(e) => panic!("{e}"),
            }
        };
        let root = conn.setup().roots[screen].root;
        Desk {
            conn,
            root,
            _turn: turn,
        }
    }

    fn atom(&self, name: &str) -> u32 {
        let cookie = self.conn.intern_atom(false, name.as_bytes()).unwrap();
        cookie.reply().unwrap().atom
    }

    /// A window that is never mapped: no window manager runs to show it.
    fn window(&self) -> Window {
        let w = self.conn.generate_id().unwrap();
        let aux = CreateWindowAux::new();
        let class = WindowClass::INPUT_OUTPUT;
        let cookie = self
            .conn
            .create_window(0, w, self.root, 0, 0, 9, 9, 0, class, 0, &aux)
            .unwrap();
        cookie.check().unwrap();
        w
    }

    fn set8(&self, w: Window, name: &str, kind: impl Into<u32>, value: &[u8]) {
        let (prop, kind) = (self.atom(name), kind.into());
        let cookie = self
            .conn
            .change_property8(PropMode::REPLACE, w, prop, kind, value);
        cookie.unwrap().check().unwrap();
    }

    fn set32(&self, w: Window, name: &str, kind: AtomEnum, value: u32) {
        let prop = self.atom(name);
        let cookie = self
            .conn
            .change_property32(PropMode::REPLACE, w, prop, kind, &[value]);
        cookie.unwrap().check().unwrap();
    }

    fn unset(&self, w: Window, name: &str) {
        let cookie = self.conn.delete_property(w, self.atom(name)).unwrap();
        cookie.check().unwrap();
    }

    fn activate(&self, w: Window) {
        self.set32(self.root, "_NET_ACTIVE_WINDOW", AtomEnum::WINDOW, w);
    }
}

fn pid() -> u32 {
    std::process::id()
}

#[test]
fn the_active_x11_window_is_read() {
    let Some(display) = desktop() else { return };
    let desk = Desk::open();
    let mut x11 = X11::connect(&display).unwrap();

    let w = desk.window();
    let utf8 = desk.atom("UTF8_STRING");
    desk.set8(
        w,
        "_NET_WM_NAME",
        utf8,
        "Plan for the café, draft".as_bytes(),
    );
    desk.set8(w, "WM_NAME", AtomEnum::STRING, b"an older title");
    desk.set8(w, "WM_CLASS", AtomEnum::STRING, b"notes\0Notes\0");
    desk.set32(w, "_NET_WM_PID", AtomEnum::CARDINAL, pid());
    desk.activate(w);

    let front = x11.front().unwrap();
    let app = Frontmost {
        bundle_id: "Notes".into(),
        name: "Notes".into(),
        pid: i32::try_from(pid()).unwrap(),
    };
    assert_eq!(front.app, app);
    assert_eq!(front.window_id, Some(u64::from(w)));
    assert_eq!(front.title.as_deref(), Some("Plan for the café, draft"));

    // The probe answers for the window its backend read.
    let mut probe = LinuxProbe::new(Box::new(X11::connect(&display).unwrap()), None, None);
    assert_eq!(probe.frontmost(), Some(app.clone()));
    assert_eq!(
        probe.window_title(&app).as_deref(),
        Some("Plan for the café, draft")
    );
    assert_eq!(probe.window_id(&app), Some(u64::from(w)));

    // An app that sets only the old title is still named, in Latin-1 as the old one is.
    desk.unset(w, "_NET_WM_NAME");
    desk.set8(w, "WM_NAME", AtomEnum::STRING, b"caf\xe9 menu");
    assert_eq!(x11.front().unwrap().title.as_deref(), Some("café menu"));
    desk.unset(w, "WM_NAME");
    assert_eq!(x11.front().unwrap().title, None);

    // A browser that names itself in the first half of its class is still known as one.
    desk.set8(w, "WM_CLASS", AtomEnum::STRING, b"firefox\0Wrapper\0");
    assert_eq!(x11.front().unwrap().app.bundle_id, "firefox");
    desk.set8(w, "WM_CLASS", AtomEnum::STRING, b"Navigator\0firefox\0");
    assert_eq!(x11.front().unwrap().app.bundle_id, "firefox");

    // A window with no process or no class can't be told apart, so nothing is in front.
    desk.unset(w, "_NET_WM_PID");
    assert_eq!(x11.front(), None);
    desk.set32(w, "_NET_WM_PID", AtomEnum::CARDINAL, pid());
    desk.unset(w, "WM_CLASS");
    assert_eq!(x11.front(), None);
    desk.set8(w, "WM_CLASS", AtomEnum::STRING, b"notes\0Notes\0");
    assert!(x11.front().is_some());

    // No active window, or one already gone, is nothing in front, and the next read still works.
    desk.activate(0);
    assert_eq!(x11.front(), None);
    let gone = desk.window();
    desk.conn.destroy_window(gone).unwrap().check().unwrap();
    desk.activate(gone);
    assert_eq!(x11.front(), None);
    desk.unset(desk.root, "_NET_ACTIVE_WINDOW");
    assert_eq!(x11.front(), None);
    desk.activate(w);
    assert_eq!(x11.front().unwrap().window_id, Some(u64::from(w)));
}

#[test]
fn x11_idle_is_read() {
    let Some(display) = desktop() else { return };
    let desk = Desk::open();
    let x11 = X11::connect(&display).unwrap();

    // Resetting the screensaver counts as input, as `xset s reset` does.
    let reset = desk.conn.force_screen_saver(ScreenSaver::RESET).unwrap();
    reset.check().unwrap();
    let fresh = x11.idle_secs().unwrap();
    assert!(fresh <= 1, "{fresh}");
    thread::sleep(Duration::from_millis(2100));
    let later = x11.idle_secs().unwrap();
    assert!((2..=4).contains(&later), "{later}");
}

/// A client that holds the server grabbed stalls every other; the sample gives up by its
/// deadline instead of waiting with it, and reads again once the grab is let go.
#[test]
fn a_grabbed_x11_server_gates_within_a_deadline() {
    let Some(display) = desktop() else { return };
    let desk = Desk::open();
    let mut x11 = X11::connect(&display).unwrap();
    let w = desk.window();
    desk.set8(w, "WM_CLASS", AtomEnum::STRING, b"notes\0Notes\0");
    desk.set32(w, "_NET_WM_PID", AtomEnum::CARDINAL, pid());
    desk.activate(w);
    assert!(x11.front().is_some());

    desk.conn.grab_server().unwrap().check().unwrap();
    let start = Instant::now();
    assert_eq!(x11.front(), None);
    assert_eq!(x11.idle_secs(), None);
    let took = start.elapsed();
    assert!(took < TIMEOUT * 3, "{took:?}");

    desk.conn.ungrab_server().unwrap().check().unwrap();
    assert_eq!(x11.front().unwrap().window_id, Some(u64::from(w)));
    assert!(x11.idle_secs().is_some());
}
