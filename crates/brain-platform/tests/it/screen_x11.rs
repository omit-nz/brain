//! The X11 backend of the screen probe. The tests that need a server run under the Xvfb that
//! CI starts and names in `BRAIN_SCREEN_DESKTOP`; no window manager runs there, so each test
//! makes its own window and sets the root's active window itself, as a window manager would.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Instant;

use brain_platform::screen::linux::{Backend, LinuxProbe, TIMEOUT, Unavailable, X11};
use brain_platform::screen::{Frontmost, Probe};
use rustix::net::{
    AddressFamily, SocketAddrUnix, SocketFlags, SocketType, bind, listen, socket_with,
};
use x11rb::connection::Connection as _;
use x11rb::protocol::Event;
use x11rb::protocol::sync::{ConnectionExt as _, CreateAlarmAux, Int64, TESTTYPE, VALUETYPE};
use x11rb::protocol::xproto::{
    AtomEnum, ConnectionExt as _, CreateWindowAux, GetPropertyReply, InternAtomReply, PropMode,
    QueryExtensionReply, Screen, ScreenSaver, Setup, Window, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::x11_utils::Serialize as _;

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

/// A server that has stopped accepting fills its socket's queue; a connect that waited for
/// room in it would hang the sample until the server resumed.
#[test]
fn a_full_socket_queue_is_not_waited_on() {
    // A display name reaches no socket outside this folder.
    let folder = Path::new("/tmp/.X11-unix");
    fs::create_dir_all(folder).unwrap();
    let (family, kind) = (AddressFamily::UNIX, SocketType::STREAM);
    let server = socket_with(family, kind, SocketFlags::CLOEXEC, None).unwrap();
    let (number, path) = (200..400)
        .find_map(|n| {
            let path = folder.join(format!("X{n}"));
            bind(&server, &SocketAddrUnix::new(&path).unwrap()).ok()?;
            Some((n, path))
        })
        .unwrap();
    listen(&server, 0).unwrap();
    // Linux queues one connect past a backlog of none.
    let _queued = UnixStream::connect(&path).unwrap();
    // A connect that waits never returns, and the runner ends the test.
    let connected = X11::connect(OsStr::new(&format!("unix/:{number}"))).is_some();
    fs::remove_file(&path).unwrap();
    assert!(!connected);
}

/// A display of the test's own on TCP, nothing on it yet.
fn tcp_display() -> (TcpListener, String) {
    (50..200)
        .find_map(|n| {
            let listener = TcpListener::bind(("127.0.0.1", 6000 + n)).ok()?;
            Some((listener, format!("127.0.0.1:{n}")))
        })
        .unwrap()
}

/// `n` rounded up to whole 4-byte units, as the protocol pads.
fn pad(n: usize) -> usize {
    n.div_ceil(4) * 4
}

/// Reads a client's setup request on `s` and answers it with a server of one screen.
fn handshake(s: &mut TcpStream) {
    let mut head = [0; 12];
    s.read_exact(&mut head).unwrap();
    let name = usize::from(u16::from_ne_bytes([head[6], head[7]]));
    let data = usize::from(u16::from_ne_bytes([head[8], head[9]]));
    s.read_exact(&mut vec![0; pad(name) + pad(data)]).unwrap();
    let mut setup = Setup {
        status: 1,
        protocol_major_version: 11,
        resource_id_base: 0x0020_0000,
        resource_id_mask: 0x001f_ffff,
        maximum_request_length: 0xffff,
        roots: vec![Screen {
            root: 0x100,
            root_depth: 24,
            ..Screen::default()
        }],
        ..Setup::default()
    };
    setup.length = u16::try_from((setup.serialize().len() - 8) / 4).unwrap();
    s.write_all(&setup.serialize()).unwrap();
}

/// The requests of a connect: four atoms, then the screensaver and X-Resource extensions, each
/// asked once by the probe and once by x11rb.
const CONNECT: u16 = 8;

/// The next client of `listener`, its replies sent as they are written.
fn accept(listener: &TcpListener) -> TcpStream {
    let (s, _) = listener.accept().unwrap();
    s.set_nodelay(true).unwrap();
    s
}

/// The next request on `s`: its opcode.
fn request(s: &mut TcpStream) -> u8 {
    let mut head = [0; 4];
    s.read_exact(&mut head).unwrap();
    let len = usize::from(u16::from_ne_bytes([head[2], head[3]])) * 4;
    s.read_exact(&mut vec![0; len - 4]).unwrap();
    head[0]
}

/// The answer to a request that the probe's connect makes: an atom, or no such extension.
fn connect_reply(opcode: u8, sequence: u16, atom: u32) -> Vec<u8> {
    match opcode {
        16 => InternAtomReply {
            sequence,
            length: 0,
            atom,
        }
        .serialize()
        .to_vec(),
        98 => QueryExtensionReply {
            sequence,
            ..Default::default()
        }
        .serialize()
        .to_vec(),
        other => panic!("request {other}"),
    }
}

/// `reply`, 32 bytes at least and whole 4-byte units, as a reply is.
fn padded(mut reply: Vec<u8>) -> Vec<u8> {
    reply.resize(pad(reply.len()).max(32), 0);
    reply
}

/// Writes `reply`, padded as a reply is.
fn send(s: &mut TcpStream, reply: Vec<u8>) {
    s.write_all(&padded(reply)).unwrap();
}

/// The reply to the property asked as request `sequence`.
fn property(sequence: u16, format: u8, type_: u32, value: Vec<u8>) -> Vec<u8> {
    GetPropertyReply {
        format,
        sequence,
        length: u32::try_from(value.len().div_ceil(4)).unwrap(),
        type_,
        bytes_after: 0,
        value_len: u32::try_from(value.len() / usize::from(format / 8)).unwrap(),
        value,
    }
    .serialize()
}

/// A server of the test's own on a TCP display, which answers the probe's connect and its
/// reads of the window in front up to the title, then stalls: a read that fails, by its
/// deadline, after the window's app was read.
fn stalls_at_the_title() -> (String, thread::JoinHandle<()>) {
    let (listener, display) = tcp_display();
    let serve = thread::spawn(move || {
        let mut s = accept(&listener);
        handshake(&mut s);
        let (window, mut properties) = (0x0020_0001_u32, 0);
        for sequence in 1_u16.. {
            let opcode = request(&mut s);
            let reply = if opcode == 20 {
                properties += 1;
                match properties {
                    1 => property(sequence, 32, 33, window.to_ne_bytes().to_vec()),
                    2 => property(sequence, 32, 6, pid().to_ne_bytes().to_vec()),
                    3 => property(sequence, 8, 31, b"notes\0Notes\0".to_vec()),
                    // The title and the old title are both asked; neither is answered, and
                    // the connection is held until the probe lets it go.
                    4 => continue,
                    _ => {
                        while s.read(&mut [0; 64]).is_ok_and(|n| n > 0) {}
                        break;
                    }
                }
            } else {
                connect_reply(opcode, sequence, 300 + u32::from(sequence))
            };
            send(&mut s, reply);
        }
    });
    (display, serve)
}

/// The major opcode the test's server gives X-Resource.
const X_RESOURCE: u8 = 150;

/// The window [`answers_one_window`]'s server tells of.
struct Told {
    /// The server's X-Resource version, if it has the extension; it knows no pid for the
    /// window's client.
    x_resource: Option<(u16, u16)>,
    /// What the window says its process is.
    pid: u32,
    class: &'static [u8],
    refuses_title: bool,
}

impl Default for Told {
    fn default() -> Told {
        Told {
            x_resource: None,
            pid: pid(),
            class: b"notes\0Notes\0",
            refuses_title: false,
        }
    }
}

/// A server of the test's own on a TCP display that answers the probe's connect and one read of
/// the window in front, as `window` says.
fn answers_one_window(window: Told) -> (String, thread::JoinHandle<()>) {
    let (listener, display) = tcp_display();
    let serve = thread::spawn(move || {
        let mut s = accept(&listener);
        handshake(&mut s);
        for sequence in 1..=CONNECT {
            let opcode = request(&mut s);
            // The connect asks for X-Resource after the screensaver, both times.
            let reply = if (sequence == 6 || sequence == CONNECT) && window.x_resource.is_some() {
                QueryExtensionReply {
                    sequence,
                    present: true,
                    major_opcode: X_RESOURCE,
                    ..Default::default()
                }
                .serialize()
                .to_vec()
            } else {
                connect_reply(opcode, sequence, 300 + u32::from(sequence))
            };
            send(&mut s, reply);
        }
        // With the extension, its version is asked.
        let mut at = CONNECT;
        if let Some((major, minor)) = window.x_resource {
            assert_eq!(request(&mut s), X_RESOURCE);
            at += 1;
            let mut version = vec![1, 0];
            version.extend(at.to_ne_bytes());
            version.extend(0_u32.to_ne_bytes());
            version.extend(major.to_ne_bytes());
            version.extend(minor.to_ne_bytes());
            send(&mut s, version);
        }
        // The active window is asked alone, then everything about it at once.
        assert_eq!(request(&mut s), 20);
        at += 1;
        let id = 0x0020_0001_u32.to_ne_bytes().to_vec();
        send(&mut s, property(at, 32, 33, id));
        let mut told = [
            (32, 6, window.pid.to_ne_bytes().to_vec()),
            (8, 31, window.class.to_vec()),
            (8, 0, Vec::new()),
            (8, 0, Vec::new()),
        ]
        .into_iter()
        .enumerate();
        let asks_client = window.x_resource.is_some_and(|had| had >= (1, 2));
        let mut replies = Vec::new();
        for _ in 0..4 + u16::from(asks_client) {
            at += 1;
            replies.extend(padded(match request(&mut s) {
                20 => {
                    let (n, (format, type_, value)) = told.next().unwrap();
                    if n == 2 && window.refuses_title {
                        // An error, BadWindow.
                        let mut error = vec![0, 3];
                        error.extend(at.to_ne_bytes());
                        error
                    } else {
                        property(at, format, type_, value)
                    }
                }
                // X-Resource's reply with no ids.
                X_RESOURCE => {
                    let mut none = vec![1, 0];
                    none.extend(at.to_ne_bytes());
                    none
                }
                other => panic!("request {other}"),
            }));
        }
        // One write, so the probe has every reply before it can let the connection go.
        s.write_all(&replies).unwrap();
        while s.read(&mut [0; 64]).is_ok_and(|n| n > 0) {}
    });
    (display, serve)
}

/// A server of the test's own on a TCP display that answers the probe's first connect, then
/// goes down: it drops that connection at its next request and holds every later one without
/// answering, so each connect waits out its deadline. The count is of the connects after the first.
fn goes_down() -> (String, Receiver<()>) {
    let (listener, display) = tcp_display();
    let (counted, tries) = mpsc::channel();
    thread::spawn(move || {
        let mut s = accept(&listener);
        handshake(&mut s);
        for sequence in 1..=CONNECT {
            let opcode = request(&mut s);
            send(
                &mut s,
                connect_reply(opcode, sequence, 300 + u32::from(sequence)),
            );
        }
        // The next request, the first read of a sample, is not answered: the connection drops.
        request(&mut s);
        drop(s);
        let mut held = Vec::new();
        for s in listener.incoming() {
            held.push(s);
            if counted.send(()).is_err() {
                break;
            }
        }
    });
    (display, tries)
}

/// A title read that fails is a connection that failed, so the window it was read for is
/// gated, not shown untitled.
#[test]
fn a_failed_x11_title_read_gates() {
    let (display, serve) = stalls_at_the_title();
    let mut x11 = X11::connect(OsStr::new(&display)).unwrap();
    assert_eq!(x11.front(), None);
    drop(x11);
    serve.join().unwrap();
}

/// x11rb holds its own lock while it parses an error to this question, and takes it again: the
/// probe asks it first. A connect that hangs never returns, and the runner ends the test.
#[test]
fn an_error_to_the_extension_question_ends_the_connect() {
    let (listener, display) = tcp_display();
    let serve = thread::spawn(move || {
        let mut s = accept(&listener);
        handshake(&mut s);
        for sequence in 1..=4 {
            let opcode = request(&mut s);
            send(
                &mut s,
                connect_reply(opcode, sequence, 300 + u32::from(sequence)),
            );
        }
        assert_eq!(request(&mut s), 98);
        // BadAlloc.
        let mut error = vec![0, 11];
        error.extend(5_u16.to_ne_bytes());
        send(&mut s, error);
        while s.read(&mut [0; 64]).is_ok_and(|n| n > 0) {}
    });
    assert!(X11::connect(OsStr::new(&display)).is_none());
    serve.join().unwrap();
}

/// With no X-Resource, the window's word for its process is all there is.
#[test]
fn an_x11_server_without_x_resource_takes_the_windows_pid() {
    let (display, serve) = answers_one_window(Told::default());
    let mut x11 = X11::connect(OsStr::new(&display)).unwrap();
    let front = x11.front().unwrap();
    assert_eq!(front.app.pid, i32::try_from(pid()).unwrap());
    assert_eq!(front.app.bundle_id, "Notes");
    drop(x11);
    serve.join().unwrap();
}

/// A client the server has no pid for, as one from another host: what its window says is no pid
/// on this host.
#[test]
fn an_x11_client_with_no_pid_on_this_host_is_gated() {
    let (display, serve) = answers_one_window(Told {
        x_resource: Some((1, 2)),
        ..Told::default()
    });
    let mut x11 = X11::connect(OsStr::new(&display)).unwrap();
    assert_eq!(x11.front(), None);
    drop(x11);
    serve.join().unwrap();
}

/// Asking a client's process came in X-Resource 1.2; an older server's answer is an error.
#[test]
fn an_x11_server_with_an_old_x_resource_takes_the_windows_pid() {
    let (display, serve) = answers_one_window(Told {
        x_resource: Some((1, 0)),
        ..Told::default()
    });
    let mut x11 = X11::connect(OsStr::new(&display)).unwrap();
    let front = x11.front().unwrap();
    assert_eq!(front.app.pid, i32::try_from(pid()).unwrap());
    drop(x11);
    serve.join().unwrap();
}

#[test]
fn an_x11_window_whose_pid_is_zero_is_gated() {
    let (display, serve) = answers_one_window(Told {
        pid: 0,
        class: b"firefox\0firefox\0",
        ..Told::default()
    });
    let mut x11 = X11::connect(OsStr::new(&display)).unwrap();
    assert_eq!(x11.front(), None);
    drop(x11);
    serve.join().unwrap();
}

#[test]
fn an_x11_title_the_server_refuses_gates() {
    let (display, serve) = answers_one_window(Told {
        refuses_title: true,
        ..Told::default()
    });
    let mut x11 = X11::connect(OsStr::new(&display)).unwrap();
    assert_eq!(x11.front(), None);
    drop(x11);
    serve.join().unwrap();
}

/// The major opcode the test's server gives the screensaver.
const SCREENSAVER: u8 = 151;

/// A server with no screensaver extension can't say how long nobody has touched it.
#[test]
fn an_x11_server_with_no_idle_signal_keeps_capture_off() {
    let reached = Reached::default();
    let display = answers_connects(&reached, false);
    let x11 = [("XDG_SESSION_TYPE", "x11"), ("DISPLAY", display.as_str())];
    assert_eq!(
        LinuxProbe::open_with(env(&x11)).err(),
        Some(Unavailable::NoIdleSignal)
    );
}

/// The server counts idle in milliseconds.
#[test]
fn x11_idle_is_told_in_seconds() {
    let display = answers_connects(&Reached::default(), true);
    let x11 = X11::connect(OsStr::new(&display)).unwrap();
    assert_eq!(x11.idle_secs(), Some(7));
}

/// What the probe's open reached, in order: `x11` for a connect to the display, `bus` for the
/// session bus.
type Reached = Arc<Mutex<Vec<&'static str>>>;

/// A server of the test's own on a TCP display that answers every connect and logs it.
fn answers_connects(reached: &Reached, screensaver: bool) -> String {
    let (listener, display) = tcp_display();
    let reached = Arc::clone(reached);
    thread::spawn(move || {
        let mut held = Vec::new();
        loop {
            let mut s = accept(&listener);
            reached.lock().unwrap().push("x11");
            handshake(&mut s);
            for sequence in 1..=CONNECT {
                let opcode = request(&mut s);
                // The connect asks for the screensaver fifth and seventh.
                let reply = if (sequence == 5 || sequence == 7) && screensaver {
                    QueryExtensionReply {
                        sequence,
                        present: true,
                        major_opcode: SCREENSAVER,
                        ..Default::default()
                    }
                    .serialize()
                    .to_vec()
                } else {
                    connect_reply(opcode, sequence, 300 + u32::from(sequence))
                };
                send(&mut s, reply);
            }
            if screensaver {
                assert_eq!(request(&mut s), SCREENSAVER);
                let mut idle = vec![1, 0];
                idle.extend((CONNECT + 1).to_ne_bytes());
                // Its length, the saver's window and the time to the saver, then 7000 ms idle.
                idle.extend([0_u32, 0, 0, 7000].into_iter().flat_map(u32::to_ne_bytes));
                send(&mut s, idle);
            }
            held.push(s);
        }
    });
    display
}

/// A session bus that logs the probe reaching it, then hangs up, so there is no bus.
fn hangs_up_bus(dir: &Path, reached: &Reached) -> (String, thread::JoinHandle<()>) {
    let path = dir.join("bus");
    let listener = UnixListener::bind(&path).unwrap();
    let reached = Arc::clone(reached);
    let serve = thread::spawn(move || {
        let (s, _) = listener.accept().unwrap();
        reached.lock().unwrap().push("bus");
        drop(s);
    });
    (format!("unix:path={}", path.display()), serve)
}

/// An X11 session connects to its display before any bus is asked, so a display that can't be
/// reached is `NoDisplay` whatever the bus.
#[test]
fn an_x11_session_opens_x11_before_the_session_bus() {
    let reached = Reached::default();
    let display = answers_connects(&reached, true);
    let dir = tempfile::tempdir().unwrap();
    let (bus, serve) = hangs_up_bus(dir.path(), &reached);
    let x11 = [
        ("XDG_SESSION_TYPE", "x11"),
        ("DISPLAY", display.as_str()),
        ("DBUS_SESSION_BUS_ADDRESS", bus.as_str()),
    ];
    assert_eq!(
        LinuxProbe::open_with(env(&x11)).err(),
        Some(Unavailable::NoAccessibilityBus)
    );
    serve.join().unwrap();
    assert_eq!(*reached.lock().unwrap(), ["x11", "bus"]);
}

/// A Wayland session never opens X11, though Xwayland names a display beside it.
#[test]
fn a_wayland_session_never_opens_x11() {
    let reached = Reached::default();
    let display = answers_connects(&reached, true);
    let dir = tempfile::tempdir().unwrap();
    let (bus, serve) = hangs_up_bus(dir.path(), &reached);
    let wayland = [
        ("XDG_SESSION_TYPE", "wayland"),
        ("WAYLAND_DISPLAY", "wayland-0"),
        ("DISPLAY", display.as_str()),
        ("DBUS_SESSION_BUS_ADDRESS", bus.as_str()),
    ];
    assert_eq!(
        LinuxProbe::open_with(env(&wayland)).err(),
        Some(Unavailable::NoAccessibilityBus)
    );
    serve.join().unwrap();
    assert_eq!(*reached.lock().unwrap(), ["bus"]);
}

/// A server that is down costs a sample one connect, not one for idle and one again for the
/// window in front: a failed connect is not tried again by the read that follows it.
#[test]
fn a_down_x11_server_costs_one_connect_a_sample() {
    let (display, tries) = goes_down();
    let mut x11 = X11::connect(OsStr::new(&display)).unwrap();
    // A sample asks idle, then the window in front; this one finds the connection dropped.
    assert_eq!(x11.idle_secs(), None);
    assert_eq!(x11.front(), None);
    for sample in 1..=3 {
        assert_eq!(x11.idle_secs(), None);
        assert_eq!(x11.front(), None);
        tries.recv().unwrap();
        assert!(tries.try_recv().is_err(), "connects in sample {sample}");
    }
    // A read of the window in front with no idle before it still connects.
    assert_eq!(x11.front(), None);
    tries.recv().unwrap();
    assert!(tries.try_recv().is_err());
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
        let (conn, screen) = RustConnection::connect(None).unwrap();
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
    // An old title set as UTF-8 is read as it was set.
    desk.set8(w, "WM_NAME", utf8, "na\u{ef}ve menu".as_bytes());
    assert_eq!(
        x11.front().unwrap().title.as_deref(),
        Some("na\u{ef}ve menu")
    );
    desk.unset(w, "WM_NAME");
    assert_eq!(x11.front().unwrap().title, None);

    // A browser that names itself in the first half of its class is still known as one.
    desk.set8(w, "WM_CLASS", AtomEnum::STRING, b"firefox\0Wrapper\0");
    assert_eq!(x11.front().unwrap().app.bundle_id, "firefox");
    desk.set8(w, "WM_CLASS", AtomEnum::STRING, b"Navigator\0firefox\0");
    assert_eq!(x11.front().unwrap().app.bundle_id, "firefox");

    // The process is the one the server says made the window, whatever the window says.
    let own = i32::try_from(pid()).unwrap();
    desk.set32(w, "_NET_WM_PID", AtomEnum::CARDINAL, 1);
    assert_eq!(x11.front().unwrap().app.pid, own);
    desk.unset(w, "_NET_WM_PID");
    assert_eq!(x11.front().unwrap().app.pid, own);
    desk.set32(w, "_NET_WM_PID", AtomEnum::CARDINAL, pid());

    // A window with no class can't be told apart, so nothing is in front.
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

/// Returns once the server says nobody has touched it for `ms`: an alarm on the idle counter
/// of its XSync extension.
fn idle_for(desk: &Desk, ms: u32) {
    let conn = &desk.conn;
    conn.sync_initialize(3, 1).unwrap().reply().unwrap();
    let counters = conn.sync_list_system_counters().unwrap().reply().unwrap();
    let idle = counters
        .counters
        .iter()
        .find(|c| c.name == b"IDLETIME")
        .unwrap();
    let alarm = conn.generate_id().unwrap();
    let due = CreateAlarmAux::new()
        .counter(idle.counter)
        .value_type(VALUETYPE::ABSOLUTE)
        .value(Int64 { hi: 0, lo: ms })
        .test_type(TESTTYPE::POSITIVE_COMPARISON)
        .delta(Int64 { hi: 0, lo: 0 })
        .events(1);
    conn.sync_create_alarm(alarm, &due)
        .unwrap()
        .check()
        .unwrap();
    while !matches!(conn.wait_for_event().unwrap(), Event::SyncAlarmNotify(_)) {}
    conn.sync_destroy_alarm(alarm).unwrap().check().unwrap();
}

#[test]
fn x11_idle_is_read() {
    let Some(display) = desktop() else { return };
    let desk = Desk::open();
    let x11 = X11::connect(&display).unwrap();

    // Resetting the screensaver counts as input, as `xset s reset` does.
    let reset = desk.conn.force_screen_saver(ScreenSaver::RESET).unwrap();
    reset.check().unwrap();
    assert!(x11.idle_secs().is_some());
    idle_for(&desk, 1000);
    let later = x11.idle_secs().unwrap();
    assert!(later >= 1, "{later}");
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
    // A read with no deadline never returns, and the runner ends the test.
    assert_eq!(x11.front(), None);
    assert_eq!(x11.idle_secs(), None);

    // The next sample, idle first as a sample asks, connects again and reads both.
    desk.conn.ungrab_server().unwrap().check().unwrap();
    assert!(x11.idle_secs().is_some());
    assert_eq!(x11.front().unwrap().window_id, Some(u64::from(w)));
}

/// Idle has a deadline of its own: on a connection no window was read on, a grab gates idle by
/// its deadline.
#[test]
fn a_grabbed_x11_server_gates_idle_on_a_fresh_connection() {
    let Some(display) = desktop() else { return };
    let desk = Desk::open();
    let x11 = X11::connect(&display).unwrap();
    assert!(x11.idle_secs().is_some());

    desk.conn.grab_server().unwrap().check().unwrap();
    let start = Instant::now();
    assert_eq!(x11.idle_secs(), None);
    let took = start.elapsed();
    assert!(took >= TIMEOUT / 2, "{took:?}");
    desk.conn.ungrab_server().unwrap().check().unwrap();
}

/// The sample asks idle before the window in front, so a connection that failed is made again
/// on the way to idle too: once the server answers, the next sample reads idle and the window.
#[test]
fn a_broken_x11_connection_is_made_again_for_idle() {
    let Some(display) = desktop() else { return };
    let desk = Desk::open();
    let w = desk.window();
    desk.set8(w, "WM_CLASS", AtomEnum::STRING, b"notes\0Notes\0");
    desk.set32(w, "_NET_WM_PID", AtomEnum::CARDINAL, pid());
    desk.activate(w);
    let mut probe = LinuxProbe::new(Box::new(X11::connect(&display).unwrap()), None, None);

    desk.conn.grab_server().unwrap().check().unwrap();
    assert_eq!(probe.idle_secs(), u64::MAX);
    desk.conn.ungrab_server().unwrap().check().unwrap();

    assert!(probe.idle_secs() < u64::MAX);
    let front = probe.frontmost().unwrap();
    assert_eq!(probe.window_id(&front), Some(u64::from(w)));
}
