//! The real tray host probe, asked in a child process so it has a session bus of its own.

use std::os::unix::net::UnixListener;
use std::process::Command;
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

    fn name_has_owner(&self, name: &str) -> bool {
        self.watcher_owned && name == "org.kde.StatusNotifierWatcher"
    }
}

struct Watcher(bool);

#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        self.0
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
    probe_watcher(true, Watcher(true), "host");
}

#[test]
fn a_watcher_with_no_host_is_nowhere_to_show_the_icon() {
    probe_watcher(true, Watcher(false), "none");
}

#[test]
fn a_watcher_that_cannot_say_is_nowhere_to_show_the_icon() {
    probe_watcher(true, Bare, "none");
}

/// A call to a name nobody owns may start a program.
#[test]
fn a_watcher_name_nobody_owns_is_never_called() {
    probe_watcher(false, Watcher(true), "none");
}
