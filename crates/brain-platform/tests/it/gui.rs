//! The real tray host probe, asked in a child process so it has a session bus of its own.

use std::os::unix::net::UnixListener;
use std::process::Command;
use std::time::{Duration, Instant};

const CHILD: &str = "BRAIN_TEST_PROBE";

#[test]
fn probe_child() {
    if std::env::var_os(CHILD).is_some() {
        assert!(!brain_platform::gui::host_present());
    }
}

fn no_host_on(bus: &str) {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "gui::probe_child"])
        .env("DBUS_SESSION_BUS_ADDRESS", bus)
        .env(CHILD, "1")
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
    assert!(status.success(), "a host was found");
}

#[test]
fn host_present_is_false_with_no_session_bus() {
    no_host_on("unix:path=/nonexistent/bus");
}

#[test]
fn host_present_is_false_on_a_bus_that_never_answers() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bus");
    let _silent = UnixListener::bind(&path).unwrap();
    no_host_on(&format!("unix:path={}", path.display()));
}
