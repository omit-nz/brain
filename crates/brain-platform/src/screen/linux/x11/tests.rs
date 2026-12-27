use std::cell::{Cell, RefCell};
use std::io::{ErrorKind, Write as _};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use rustix::net::{
    AddressFamily, SocketAddrUnix, SocketFlags, SocketType, bind, listen, socket_with,
};
use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{AtomEnum, GetPropertyReply, MAPPING_NOTIFY_EVENT, Setup};
use x11rb::rust_connection::{DefaultStream, RustConnection};

use super::{Atoms, Server, Timed, X11, app_id, old_name, open, resolve};
use crate::screen::linux::Backend;
use crate::screen::{AppKind, Os, app_kind};

/// A host name that a slow resolver holds is gated by the connect's deadline, not by the
/// resolver's own timeout.
#[test]
fn a_slow_host_lookup_ends_by_the_deadline() {
    let (held, release) = mpsc::channel::<()>();
    // Answers only once the test lets it go, so a lookup that waits for it never returns.
    let slow = move || {
        let _ = release.recv();
        Ok(Vec::new())
    };
    let found = resolve(slow, Instant::now() + Duration::from_millis(200));
    assert_eq!(found.unwrap_err().kind(), ErrorKind::TimedOut);
    drop(held);
}

/// A `/proc` folder of one process, whose cgroup is `cgroup`.
fn process(cgroup: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("cgroup"), cgroup).unwrap();
    dir
}

/// A process a desktop started under the desktop id `id`.
fn started(id: &str) -> tempfile::TempDir {
    process(&format!(
        "0::/user.slice/app.slice/app-gnome-{id}-4211.scope\n"
    ))
}

/// A process no desktop started, as one run by a window manager.
fn plain() -> tempfile::TempDir {
    process("0::/user.slice/user-1000.slice/session-2.scope\n")
}

/// Apps the catalogue lists by desktop id, with the two halves of `WM_CLASS` their toolkit
/// gives a window by default, which is the program's name, and their desktop id.
const BY_DESKTOP_ID: &[(&str, &str, &str, AppKind)] = &[
    ("geary", "Geary", "org.gnome.Geary", AppKind::Mail),
    (
        "evolution",
        "Evolution",
        "org.gnome.Evolution",
        AppKind::Mail,
    ),
    ("kmail2", "kmail2", "org.kde.kmail2", AppKind::Mail),
    (
        "secrets",
        "Secrets",
        "org.gnome.World.Secrets",
        AppKind::Password,
    ),
    (
        "seahorse",
        "Seahorse",
        "org.gnome.seahorse.Application",
        AppKind::Password,
    ),
    (
        "kwalletmanager5",
        "kwalletmanager5",
        "org.kde.kwalletmanager5",
        AppKind::Password,
    ),
    ("kmymoney", "kmymoney", "org.kde.kmymoney", AppKind::Finance),
    ("skrooge", "skrooge", "org.kde.skrooge", AppKind::Finance),
    ("health", "Health", "dev.Cogitri.Health", AppKind::Health),
];

fn kind_of(instance: &str, class: &str, dir: &Path) -> Option<AppKind> {
    app_kind(Os::Linux, &app_id(instance, class, dir)?)
}

#[test]
fn an_app_listed_by_desktop_id_is_known_by_its_program_name() {
    let dir = plain();
    for &(instance, class, _, kind) in BY_DESKTOP_ID {
        assert_eq!(kind_of(instance, class, dir.path()), Some(kind), "{class}");
    }
    let browser = kind_of("epiphany", "Epiphany", dir.path());
    assert!(matches!(browser, Some(AppKind::Browser(_))), "{browser:?}");
}

#[test]
fn a_window_named_otherwise_is_gated_by_the_desktop_id_it_was_started_under() {
    for &(_, _, desktop, kind) in BY_DESKTOP_ID {
        let dir = started(desktop);
        assert_eq!(
            app_id("wrapper", "Wrapper", dir.path()).as_deref(),
            Some(desktop)
        );
        assert_eq!(app_kind(Os::Linux, desktop), Some(kind), "{desktop}");
    }
    // A browser is gated too, though it is on by default: its windows can't say they are
    // private.
    let dir = started("org.gnome.Epiphany");
    assert_eq!(
        app_id("wrapper", "Wrapper", dir.path()).as_deref(),
        Some("org.gnome.Epiphany")
    );
}

/// A process inherits its desktop id from what started it.
#[test]
fn an_inherited_desktop_id_never_ungates_or_renames_a_window() {
    // An app run from a terminal keeps its own name.
    let terminal = started("org.kde.konsole");
    assert_eq!(
        app_id("gimp", "Gimp", terminal.path()).as_deref(),
        Some("Gimp")
    );
    // A window the catalogue knows keeps its own name over what started it.
    let mail = started("org.gnome.Evolution");
    assert_eq!(
        app_id("Navigator", "firefox", mail.path()).as_deref(),
        Some("firefox")
    );
    // A window with neither half has no name to keep, and a terminal's is not its own.
    assert_eq!(app_id("", "", terminal.path()), None);
}

#[test]
fn a_cgroup_that_cannot_be_read_gates_an_app_the_window_does_not_name() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(app_id("notes", "Notes", dir.path()), None);
    assert_eq!(
        app_id("Navigator", "firefox", dir.path()).as_deref(),
        Some("firefox")
    );
}

#[test]
fn an_old_title_is_read_by_its_type() {
    let utf8 = 300;
    let name = |type_: u32, value: &[u8]| {
        let reply = GetPropertyReply {
            type_,
            value: value.to_vec(),
            ..GetPropertyReply::default()
        };
        old_name(&reply, utf8)
    };
    let cafe = Some("café".to_owned());
    assert_eq!(name(utf8, "café".as_bytes()), cafe);
    assert_eq!(name(AtomEnum::STRING.into(), b"caf\xe9"), cafe);
    // Compound text is not decoded.
    assert_eq!(name(301, b"caf\xe9"), None);
}

/// A server that has stopped accepting fills its socket's queue; a connect that waited for
/// room in it would hang the sample until the server resumed.
#[test]
fn a_full_socket_queue_is_not_waited_on() {
    // A display name reaches no socket outside this folder.
    let folder = Path::new("/tmp/.X11-unix");
    std::fs::create_dir_all(folder).unwrap();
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
    let deadline = Instant::now() + Duration::from_secs(1);
    let connected = open(&format!("unix/:{number}"), deadline).is_some();
    std::fs::remove_file(&path).unwrap();
    assert!(!connected);
}

/// The server sends `MappingNotify` to every client, and x11rb keeps each event until it is
/// taken, so a read takes them. The read is due by a deadline of its own, though the one the
/// connection was made by is past.
#[test]
fn a_read_takes_the_events_off_the_connection() {
    let (client, mut server) = UnixStream::pair().unwrap();
    let (inner, _) = DefaultStream::from_unix_stream(client).unwrap();
    let made = Instant::now();
    let deadline = Cell::new(made);
    let setup = Setup {
        resource_id_base: 0x0020_0000,
        resource_id_mask: 0x001f_ffff,
        ..Setup::default()
    };
    let conn = RustConnection::for_connected_stream(Timed { inner, deadline }, setup).unwrap();
    let atoms = Atoms {
        _NET_ACTIVE_WINDOW: 300,
        _NET_WM_NAME: 301,
        _NET_WM_PID: 302,
        UTF8_STRING: 303,
    };
    let x11 = X11 {
        display: String::new(),
        server: RefCell::new(Some(Server {
            conn,
            root: 0x100,
            atoms,
            screensaver: false,
            x_resource: false,
            broken: Cell::new(false),
        })),
        failed: Cell::new(false),
    };
    let mut event = [0; 32];
    event[0] = MAPPING_NOTIFY_EVENT;
    server.write_all(&event.repeat(3)).unwrap();

    // With no screensaver, idle asks the server nothing.
    assert_eq!(x11.idle_secs(), None);
    let held = x11.server.borrow();
    let held = held.as_ref().unwrap();
    assert!(held.conn.poll_for_event().unwrap().is_none());
    assert!(!held.broken.get());
    assert!(held.conn.stream().deadline.get() > made);
}
