use std::io;

use brain_index::files;
use brain_platform::dirs::Dirs;
use brain_platform::fs::Lock;
use brain_screen::{Keys, NewSegment, Store};
use jiff::Timestamp;
use zeroize::Zeroizing;

use super::lines;

/// A key a test keeps itself.
struct TestKey;

impl Keys for TestKey {
    fn load(&self) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        Ok(Some(Zeroizing::new(vec![5; 32])))
    }
    fn store(&self, _: &[u8]) -> io::Result<()> {
        Ok(())
    }
}

/// A key the system's store refuses, as it can after an update.
struct Refused;

impl Keys for Refused {
    fn load(&self) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        Err(io::Error::other("refused"))
    }
    fn store(&self, _: &[u8]) -> io::Result<()> {
        Ok(())
    }
}

/// A key that is gone from the system's store.
struct Missing;

impl Keys for Missing {
    fn load(&self) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        Ok(None)
    }
    fn store(&self, _: &[u8]) -> io::Result<()> {
        Ok(())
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
    assert!(said.contains("its key is gone"), "{said}");

    let (_paused, dirs) = record(true);
    let _tray = tray(&dirs);
    Store::open(&dirs, &TestKey)
        .unwrap()
        .pause(now().as_second() - 60, now().as_second() + 600, "person")
        .unwrap();
    let said = lines(&dirs, now(), &TestKey, ready).join("\n");
    assert!(said.starts_with("screen context: paused until "), "{said}");

    // A pause with no end holds until it is resumed.
    let (_held, dirs) = record(true);
    let _tray = tray(&dirs);
    let sql =
        "INSERT INTO screen_pauses (started_at, ended_at, reason) VALUES (?1, NULL, 'person')";
    let store = Store::open(&dirs, &TestKey).unwrap();
    store.conn().execute(sql, [now().as_second() - 60]).unwrap();
    let said = lines(&dirs, now(), &TestKey, ready);
    assert_eq!(said, ["screen context: paused until it is resumed"]);

    // The job waits on a probe that stopped answering: on, and not reading.
    let (_waiting, dirs) = record(true);
    let _tray = tray(&dirs);
    let store = Store::open(&dirs, &TestKey).unwrap();
    let since = (now().as_second() - 30).to_string();
    store.set_setting(super::WAITING, &since).unwrap();
    let said = lines(&dirs, now(), &TestKey, ready).join("\n");
    assert!(
        said.starts_with("screen context: on, but the screen probe has not answered since "),
        "{said}"
    );
    assert!(said.contains("samples are skipped"), "{said}");

    // The reason the probe gives for not opening is said as it gives it.
    let (_on, dirs) = record(true);
    let _tray = tray(&dirs);
    let why = "the desktop gives no window to read";
    let said = lines(&dirs, now(), &TestKey, || Err(why.to_string()));
    assert_eq!(said, [format!("screen context: off, {why}")]);
    assert_eq!(lines(&dirs, now(), &TestKey, ready), ["screen context: on"]);
}

#[test]
fn a_pending_purge_is_said_in_status() {
    let (_dir, dirs) = record(true);
    let _tray = tray(&dirs);
    let at = now().as_second() - 60;
    let store = Store::open(&dirs, &TestKey).unwrap();
    store
        .open_segment(&NewSegment {
            bundle_id: "org.example.Notes".into(),
            title: "Plan".into(),
            url: String::new(),
            started_at: at,
            private: false,
            stretch_id: Some(1),
        })
        .unwrap();
    assert_eq!(lines(&dirs, now(), &TestKey, ready), ["screen context: on"]);
    // A reader holds the WAL, so the delete's checkpoint cannot finish.
    let reader = Store::open(&dirs, &TestKey).unwrap();
    reader.conn().execute_batch("BEGIN").unwrap();
    let rows: i64 = reader
        .conn()
        .query_row("SELECT count(*) FROM screen_segments", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 1);
    store.delete_range(0, now().as_second()).unwrap();
    let said = lines(&dirs, now(), &TestKey, ready);
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(said[1].contains("not yet wiped from the file"), "{said:?}");
}
