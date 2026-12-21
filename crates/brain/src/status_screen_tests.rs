use std::io;

use brain_index::files;
use brain_platform::dirs::Dirs;
use brain_platform::fs::Lock;
use brain_screen::{Keys, Store};
use jiff::Timestamp;
use zeroize::Zeroizing;

use super::lines;

/// A key a test keeps itself.
struct TestKey;

impl Keys for TestKey {
    fn load(&self) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        Ok(Some(Zeroizing::new(vec![5; 32])))
    }
}

/// A key the system's store refuses, as it can after an update.
struct Refused;

impl Keys for Refused {
    fn load(&self) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        Err(io::Error::other("refused"))
    }
}

/// A key that is gone from the system's store.
struct Missing;

impl Keys for Missing {
    fn load(&self) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        Ok(None)
    }
}

fn now() -> Timestamp {
    Timestamp::from_second(2_000_000_000).unwrap()
}

fn ready() -> Result<(), String> {
    Ok(())
}

/// A brain home with a screen record, on unless `on` is false.
fn record(on: bool) -> (tempfile::TempDir, Dirs) {
    let dir = tempfile::tempdir().unwrap();
    let dirs = Dirs::from_home(dir.path());
    Store::open(&dirs, &TestKey)
        .unwrap()
        .set_enabled(on)
        .unwrap();
    (dir, dirs)
}

fn tray(dirs: &Dirs) -> Lock {
    Lock::try_acquire(&dirs.data.join(files::TRAY_LOCK))
        .unwrap()
        .unwrap()
}

#[test]
fn status_says_why_capture_is_off() {
    // Never turned on: nothing is said of a feature the person has not met.
    let none = tempfile::tempdir().unwrap();
    assert!(lines(&Dirs::from_home(none.path()), now(), &TestKey, ready).is_empty());

    let (_no_yes, dirs) = record(false);
    let _tray = tray(&dirs);
    let said = lines(&dirs, now(), &TestKey, ready);
    assert_eq!(said, ["screen context: off; it has not been turned on"]);

    let (_no_tray, dirs) = record(true);
    let said = lines(&dirs, now(), &TestKey, ready).join("\n");
    assert!(
        said.contains("off while brain-tray is not running"),
        "{said}"
    );
    assert!(said.contains("cannot start it at login yet"), "{said}");

    let (_no_key, dirs) = record(true);
    let _tray = tray(&dirs);
    let said = lines(&dirs, now(), &Refused, ready).join("\n");
    assert!(said.starts_with("screen context: off, its key"), "{said}");
    assert!(said.contains("refused"), "{said}");
    let said = lines(&dirs, now(), &Missing, ready).join("\n");
    assert!(said.contains("key is missing"), "{said}");

    let (_paused, dirs) = record(true);
    let _tray = tray(&dirs);
    Store::open(&dirs, &TestKey)
        .unwrap()
        .pause(now().as_second() - 60, now().as_second() + 600, "person")
        .unwrap();
    let said = lines(&dirs, now(), &TestKey, ready).join("\n");
    assert!(said.starts_with("screen context: paused until "), "{said}");

    // Each reason the probe gives for not opening (no bus, no display, no idle signal) is said
    // as it gives it.
    let (_on, dirs) = record(true);
    let _tray = tray(&dirs);
    for why in [
        "no accessibility bus: the desktop needs at-spi2-core running",
        "no X11 or Wayland display in this session",
        "neither GNOME's idle monitor nor logind says how long this session has been idle",
    ] {
        let said = lines(&dirs, now(), &TestKey, || Err(why.to_string())).join("\n");
        assert_eq!(said, format!("screen context: off, {why}"));
    }
    assert_eq!(lines(&dirs, now(), &TestKey, ready), ["screen context: on"]);
}

#[test]
fn a_pending_purge_is_said_in_status() {
    let (_dir, dirs) = record(true);
    let _tray = tray(&dirs);
    assert_eq!(lines(&dirs, now(), &TestKey, ready), ["screen context: on"]);
    Store::open(&dirs, &TestKey)
        .unwrap()
        .delete_range(0, now().as_second())
        .unwrap();
    let said = lines(&dirs, now(), &TestKey, ready);
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(said[1].contains("not yet wiped from the file"), "{said:?}");
}
