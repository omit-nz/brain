//! The real tray host probe, asked in a child process so it has a session bus of its own.

use std::os::unix::net::UnixListener;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use zbus::blocking::connection::Builder;

/// What the child should find: "host" or "none".
const CHILD: &str = "BRAIN_TEST_PROBE";

#[test]
fn probe_child() {
    if let Some(want) = std::env::var_os(CHILD) {
        assert_eq!(brain_platform::gui::host_present(), want == "host");
    }
}

/// A single `&` in a native label marks a shortcut letter and is not shown.
#[test]
fn a_label_is_shown_as_it_was_written() {
    assert_eq!(brain_platform::gui::menu_label("R&D"), "R&&D");
}

fn probe(bus: &str, want: &str) {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "gui::probe_child"])
        .env("DBUS_SESSION_BUS_ADDRESS", bus)
        .env(CHILD, want)
        .spawn()
        .unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() > end {
            child.kill().unwrap();
            panic!("the probe hung");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success(), "not what was wanted: {want}");
}

#[test]
fn host_present_is_false_with_no_session_bus() {
    probe("unix:path=/nonexistent/bus", "none");
}

#[test]
fn host_present_is_false_on_a_bus_that_never_answers() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bus");
    let _silent = UnixListener::bind(&path).unwrap();
    probe(&format!("unix:path={}", path.display()), "none");
}

/// The bus itself, as far as the probe asks it. Served here, since a machine that runs the tests
/// may have no bus daemon.
struct Bus {
    watcher_owned: bool,
}

#[zbus::interface(name = "org.freedesktop.DBus")]
impl Bus {
    fn hello(&self) -> &str {
        ":1.1"
    }

    fn get_name_owner(&self, name: &str) -> zbus::fdo::Result<&str> {
        if self.watcher_owned && name == "org.kde.StatusNotifierWatcher" {
            return Ok(":1.2");
        }
        Err(zbus::fdo::Error::NameHasNoOwner(name.into()))
    }
}

#[derive(Default)]
struct Watcher {
    host: bool,
    /// Whether anyone asked.
    read: Arc<AtomicBool>,
}

#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    #[zbus(property)]
    fn is_status_notifier_host_registered(
        &self,
        #[zbus(header)] header: Option<zbus::message::Header<'_>>,
    ) -> bool {
        self.read.store(true, Ordering::Relaxed);
        // Asked of the owner the bus named. Asked by the name, a bus may start a program.
        let asked = header.and_then(|h| h.destination().map(|to| to.to_string()));
        self.host && asked.as_deref() == Some(":1.2")
    }
}

/// A watcher with no such property.
struct Bare;

#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
impl Bare {}

/// Probes a bus of its own, where `watcher` answers.
fn probe_watcher(watcher_owned: bool, watcher: impl zbus::object_server::Interface, want: &str) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bus");
    let listener = UnixListener::bind(&path).unwrap();
    let served = std::thread::spawn(move || {
        #[allow(deprecated)] // `async_io_unix_stream` would need async-io named here for one call
        Builder::unix_stream(listener.accept().unwrap().0)
            .server(zbus::Guid::generate())
            .unwrap()
            .p2p()
            .serve_at("/org/freedesktop/DBus", Bus { watcher_owned })
            .unwrap()
            .serve_at("/StatusNotifierWatcher", watcher)
            .unwrap()
            .build()
            .unwrap()
    });
    probe(&format!("unix:path={}", path.display()), want);
    drop(served.join().unwrap());
}

#[test]
fn a_watcher_with_a_host_is_somewhere_to_show_the_icon() {
    let watcher = Watcher {
        host: true,
        ..Watcher::default()
    };
    probe_watcher(true, watcher, "host");
}

#[test]
fn a_watcher_with_no_host_is_nowhere_to_show_the_icon() {
    probe_watcher(true, Watcher::default(), "none");
}

#[test]
fn a_watcher_that_cannot_say_is_nowhere_to_show_the_icon() {
    probe_watcher(true, Bare, "none");
}

/// A call to a name nobody owns may start a program.
#[test]
fn a_watcher_name_nobody_owns_is_never_called() {
    let read = Arc::new(AtomicBool::new(false));
    let watcher = Watcher {
        host: true,
        read: read.clone(),
    };
    probe_watcher(false, watcher, "none");
    assert!(!read.load(Ordering::Relaxed), "it was asked all the same");
}
