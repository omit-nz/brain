//! What the commands do when the system's service tool refuses a call, on each system.

use brain_platform::service::Item;

use super::items::{item_file, register};
use super::{Setup, newer_release, update_from};

/// The call each system starts, restarts and removes an item with.
const START: &str = if cfg!(target_os = "macos") {
    "bootstrap"
} else if cfg!(windows) {
    "/create"
} else {
    "enable"
};
const RESTART: &str = if cfg!(target_os = "macos") {
    "kickstart"
} else if cfg!(windows) {
    "/run"
} else {
    "restart"
};
const REMOVE: &str = if cfg!(target_os = "macos") {
    "bootout"
} else if cfg!(windows) {
    "/delete"
} else {
    "disable"
};

#[test]
fn a_refused_start_is_said_and_fails() {
    let s = Setup::new(true);
    s.h.init();
    s.stub.refuse(START);
    let out = s.brain(&["start"]);
    let said = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{said}");
    assert!(said.contains("refused"), "{said}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(!stdout.contains("daemon is running"), "{stdout}");
}

#[test]
fn a_refused_stop_is_said_and_keeps_the_item() {
    let s = Setup::new(true);
    s.h.init();
    register(&s, Some(s.h.home.path()), Item::Daemon);
    s.stub.refuse(REMOVE);
    let out = s.brain(&["stop"]);
    let said = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{said}");
    assert!(said.contains("refused"), "{said}");
    assert!(item_file(s.user.path(), Item::Daemon).exists());
}

/// The new release is in place, so the update worked; the daemon that did not restart is said.
#[test]
fn a_refused_restart_is_said_and_the_update_stands() {
    let s = Setup::new(true);
    register(&s, Some(s.h.home.path()), Item::Daemon);
    s.stub.refuse(RESTART);
    let releases = tempfile::tempdir().unwrap();
    let hex = newer_release(releases.path());
    let out = update_from(&s, releases.path(), &hex);
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}");
    assert!(said.contains("daemon did not restart"), "{said}");
    assert!(said.contains("refused"), "{said}");
    assert!(said.contains("`brain start` tries again"), "{said}");
    assert!(!said.contains("restarted the daemon"), "{said}");
}
