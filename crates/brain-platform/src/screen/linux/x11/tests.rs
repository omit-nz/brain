use std::cell::{Cell, RefCell};
use std::io::{ErrorKind, Write as _};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use x11rb::connection::Connection as _;
use x11rb::errors::{ConnectionError, ParseError};
use x11rb::protocol::xproto::{AtomEnum, GetPropertyReply, MAPPING_NOTIFY_EVENT, Setup};
use x11rb::rust_connection::{DefaultStream, RustConnection, Stream as _};

use super::{Atoms, Server, Timed, X11, app_id, old_name, resolve};
use crate::fs::{Privacy, create_new};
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
    let found = resolve(slow, Instant::now() + Duration::from_millis(1));
    assert_eq!(found.unwrap_err().kind(), ErrorKind::TimedOut);
    drop(held);
}

/// A `/proc` folder of one process, whose cgroup is `cgroup`.
fn process(cgroup: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let file = Path::new("cgroup");
    create_new(dir.path(), file, cgroup.as_bytes(), Privacy::Normal).unwrap();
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
    ("kontact", "kontact", "org.kde.kontact", AppKind::Mail),
    (
        "kwalletmanager",
        "kwalletmanager",
        "org.kde.kwalletmanager",
        AppKind::Password,
    ),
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

/// A process inherits its desktop id from what started it, so a window that only such an id
/// gates is not named by it: one app's title would stand under another's name.
#[test]
fn a_window_only_its_inherited_desktop_id_gates_is_not_named() {
    let browser = ("", "", "org.gnome.Epiphany", AppKind::Mail);
    for &(_, _, desktop, _) in BY_DESKTOP_ID.iter().chain([&browser]) {
        let dir = started(desktop);
        let id = app_id("wrapper", "Wrapper", dir.path());
        assert_eq!(id, None, "{desktop}");
    }
    for &(_, _, desktop, kind) in BY_DESKTOP_ID {
        assert_eq!(app_kind(Os::Linux, desktop), Some(kind), "{desktop}");
    }
}

/// A process inherits its desktop id from what started it.
#[test]
fn an_inherited_desktop_id_never_ungates_a_window() {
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

/// A window renamed by its program, as `thunderbird --class work` run from a terminal or a web
/// app given `--class slack`, is still gated by the command it runs, whatever started it. A browser's process often runs under
/// another name than its package, cut at 15 bytes.
#[test]
fn a_renamed_window_is_gated_by_its_command() {
    let commands = [
        "thunderbird",
        "firefox",
        "chrome",
        "brave",
        "msedge",
        "vivaldi-bin",
        "chromium-browse",
    ];
    for parent in ["org.kde.konsole", "org.gnome.Evolution"] {
        for command in commands {
            let dir = started(parent);
            let line = format!("{command}\n");
            create_new(
                dir.path(),
                Path::new("comm"),
                line.as_bytes(),
                Privacy::Normal,
            )
            .unwrap();
            for class in ["work", "slack"] {
                let id = app_id("Navigator", class, dir.path());
                assert_eq!(id.as_deref(), Some(command), "{class} under {parent}");
            }
        }
    }
}

/// A program can rename its own `comm`, so the file it runs is read too, also once an update
/// has replaced that file.
#[test]
fn a_renamed_process_is_gated_by_the_file_it_runs() {
    for (file, name) in [
        ("/usr/lib/firefox/firefox", "firefox"),
        ("/opt/google/chrome/chrome (deleted)", "chrome"),
    ] {
        let dir = plain();
        create_new(
            dir.path(),
            Path::new("comm"),
            b"GeckoMain\n",
            Privacy::Normal,
        )
        .unwrap();
        std::os::unix::fs::symlink(file, dir.path().join("exe")).unwrap();
        let id = app_id("work", "work", dir.path());
        assert_eq!(id.as_deref(), Some(name), "{file}");
    }
}

#[test]
fn the_half_of_a_class_that_gates_wins() {
    let dir = plain();
    assert_eq!(
        app_id("evolution", "gnome-terminal-server", dir.path()).as_deref(),
        Some("evolution")
    );
}

#[test]
fn an_app_under_its_own_x11_class_is_gated() {
    let dir = plain();
    let classes = [
        "LibreWolf",
        "Mullvad Browser",
        "waterfox",
        "Tor Browser",
        "Google-chrome-beta",
        "Google-chrome-unstable",
        "Microsoft-edge-beta",
        "Microsoft-edge-dev",
        "Brave-browser-beta",
        "Brave-browser-nightly",
        "Vivaldi-snapshot",
        "Vivaldi",
    ];
    for (class, kind) in [
        ("KeePass2", AppKind::Password),
        ("Proton Mail", AppKind::Mail),
    ] {
        assert_eq!(kind_of(class, class, dir.path()), Some(kind), "{class}");
    }
    for class in classes {
        let kind = kind_of(class, class, dir.path());
        assert!(matches!(kind, Some(AppKind::Browser(_))), "{class}");
    }
    let pass = kind_of("Proton Pass", "Proton Pass", dir.path());
    assert_eq!(pass, Some(AppKind::Password));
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

/// The server sends `MappingNotify` to every client, and x11rb keeps each event until it is
/// taken, so a read takes them. The read is due by a deadline of its own, though the one the
/// connection was made by is past.
#[test]
fn a_read_takes_the_events_off_the_connection() {
    let (x11, mut server, made) = on_a_pair();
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

/// x11rb reads until nothing waits, so a server that never stops sending is ended by the
/// deadline of the read itself: past it, not even what waits is read.
#[test]
fn a_read_past_its_deadline_takes_nothing() {
    let (x11, mut server, made) = on_a_pair();
    server.write_all(&[0; 32]).unwrap();
    let held = x11.server.borrow();
    let stream = held.as_ref().unwrap().conn.stream();
    stream.deadline.set(made);
    let read = stream.read(&mut [0; 32], &mut Vec::new());
    assert_eq!(read.unwrap_err().kind(), ErrorKind::TimedOut);
}

#[test]
fn a_reply_that_does_not_parse_leaves_the_connection() {
    let (x11, _server, _) = on_a_pair();
    let held = x11.server.borrow();
    let held = held.as_ref().unwrap();
    let parse = ConnectionError::ParseError(ParseError::InvalidValue);
    assert_eq!(held.ok::<(), _>(Err(parse)), None);
    assert!(!held.broken.get());
    assert_eq!(held.ok::<(), _>(Err(ConnectionError::UnknownError)), None);
    assert!(held.broken.get());
}

/// A backend on one end of a socket pair, with no screensaver, the other end, and when its
/// connection was made, which its first deadline is.
fn on_a_pair() -> (X11, UnixStream, Instant) {
    let (client, server) = UnixStream::pair().unwrap();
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
    (x11, server, made)
}
