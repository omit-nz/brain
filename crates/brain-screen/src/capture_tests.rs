use std::io;

use brain_hours::Directory;
use brain_platform::dirs::Dirs;
use brain_platform::screen::{FakeProbe, Frontmost, Privacy};
use rusqlite::Connection;
use zeroize::Zeroizing;

use crate::{Capturer, Keys, Store};

/// A key a test keeps itself.
pub(crate) struct TestKey;

impl Keys for TestKey {
    fn load(&self) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        Ok(Some(Zeroizing::new(vec![7; 32])))
    }
}

fn directory() -> anyhow::Result<Directory> {
    Ok(Directory::default())
}

struct Fixture {
    _dir: tempfile::TempDir,
    dirs: Dirs,
    capturer: Capturer,
}

impl Fixture {
    /// A store turned on, as the person's yes leaves it.
    fn on() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let dirs = Dirs::from_home(dir.path());
        let store = Store::open(&dirs, &TestKey).unwrap();
        store.set_enabled(true).unwrap();
        Fixture {
            capturer: Capturer::new(store),
            _dir: dir,
            dirs,
        }
    }

    /// A second door to the same store, as a `brain screen` command opens it.
    fn command(&self) -> Store {
        Store::open(&self.dirs, &TestKey).unwrap()
    }

    fn tick(&mut self, probe: &mut FakeProbe, now: i64, tray: bool) {
        self.capturer.tick(probe, now, tray, &directory()).unwrap();
    }

    fn sql(&self) -> Connection {
        brain_index::db::open_read_only(&self.dirs.data.join(brain_index::files::SCREEN))
            .unwrap()
            .unwrap()
    }

    /// `(started_at, ended_at, private, marked)` of each segment, oldest first.
    fn segments(&self) -> Vec<(i64, Option<i64>, bool, bool)> {
        let conn = self.sql();
        let mut st = conn
            .prepare(
                "SELECT started_at, ended_at, private, marked FROM screen_segments ORDER BY id",
            )
            .unwrap();
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    fn outcomes(&self) -> Vec<Option<String>> {
        let conn = self.sql();
        let mut st = conn
            .prepare("SELECT outcome FROM screen_marks ORDER BY at")
            .unwrap();
        st.query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }
}

fn app() -> Frontmost {
    Frontmost {
        bundle_id: "org.example.Notes".into(),
        name: "Notes".into(),
        pid: 7,
    }
}

/// A probe that answers one sample of a plain window called `title`.
fn window(title: &str) -> FakeProbe {
    FakeProbe {
        frontmost: [Some(app()), Some(app())].into(),
        window_id: [Some(1), Some(1)].into(),
        window_title: [Some(title.to_string())].into(),
        privacy: [Privacy::Normal].into(),
        web_area: [false].into(),
        ..FakeProbe::default()
    }
}

/// A probe that answers one sample of a window holding a password field.
fn password() -> FakeProbe {
    let mut probe = window("Sign in");
    probe.password_present = [true].into();
    probe
}

#[test]
fn no_tray_no_capture() {
    let mut f = Fixture::on();
    let mut probe = window("Plan");
    f.tick(&mut probe, 100, false);
    assert!(f.segments().is_empty());
    assert!(probe.calls.borrow().is_empty(), "{:?}", probe.calls);
}

#[test]
fn a_dead_tray_closes_the_open_segment() {
    let mut f = Fixture::on();
    f.tick(&mut window("Plan"), 100, true);
    f.tick(&mut window("Plan"), 110, true);
    f.tick(&mut window("Plan"), 120, false);
    assert_eq!(f.segments(), [(100, Some(110), false, false)]);
}

#[test]
fn capture_returns_when_the_tray_does() {
    let mut f = Fixture::on();
    f.tick(&mut window("Plan"), 100, true);
    f.tick(&mut window("Plan"), 110, false);
    f.tick(&mut window("Plan"), 120, true);
    assert_eq!(
        f.segments(),
        [(100, Some(100), false, false), (120, None, false, false)]
    );
}

#[test]
fn a_mark_lands_on_the_stretch_its_time_falls_in() {
    let mut f = Fixture::on();
    f.tick(&mut window("Plan"), 100, true);
    f.tick(&mut window("Plan"), 110, true);
    f.command().mark(115, None).unwrap();
    // Not folded in until the daemon's next sample: only the daemon writes a stretch.
    assert_eq!(f.outcomes(), [None]);
    f.tick(&mut window("Plan"), 120, true);
    assert_eq!(f.outcomes(), [Some("marked".to_string())]);
    // Away for a moment and back: the stretch carries on, and its new segment keeps the mark.
    f.tick(&mut window("Mail"), 130, true);
    f.tick(&mut window("Plan"), 140, true);
    f.tick(&mut window("Plan"), 150, true);
    let marked: Vec<bool> = f.segments().iter().map(|s| s.3).collect();
    assert_eq!(marked, [true, false, true]);
}

#[test]
fn a_mark_in_a_gated_span_marks_nothing() {
    let mut f = Fixture::on();
    f.tick(&mut password(), 100, true);
    f.command().mark(105, None).unwrap();
    f.tick(&mut password(), 110, true);
    assert_eq!(f.segments(), [(100, None, true, false)]);
    assert_eq!(f.outcomes(), [Some("gated".to_string())]);
    let tray = f.command();
    assert_eq!(tray.take_gated_marks().unwrap(), 1);
    assert_eq!(tray.take_gated_marks().unwrap(), 0, "the tray is told once");
}

#[test]
fn pause_holds_inside_the_write_transaction() {
    let mut f = Fixture::on();
    let before = f.capturer.before(100, true, &directory()).unwrap();
    let read = crate::read(&mut window("Plan"), &before.ctx, &before.rules);
    assert!(read.is_ok());
    f.command().pause(101, 1_000, "person").unwrap();
    f.capturer.write(before.seen, read, 100).unwrap();
    assert!(f.segments().is_empty());
}

#[test]
fn a_delete_mid_sample_leaves_no_row() {
    let mut f = Fixture::on();
    f.tick(&mut window("Plan"), 100, true);
    let before = f.capturer.before(110, true, &directory()).unwrap();
    let read = crate::read(&mut window("Plan"), &before.ctx, &before.rules);
    assert!(read.is_ok());
    f.command().delete_range(0, 1_000).unwrap();
    f.capturer.write(before.seen, read, 110).unwrap();
    assert!(f.segments().is_empty());
    // The next sample starts afresh rather than writing to the row that went.
    f.tick(&mut window("Plan"), 120, true);
    assert_eq!(f.segments(), [(120, None, false, false)]);
}

#[test]
fn a_delete_over_a_span_with_no_segment_drops_the_sample() {
    // The first sample after the tray returns: no segment yet, so the delete removes no row.
    let mut f = Fixture::on();
    let before = f.capturer.before(110, true, &directory()).unwrap();
    let read = crate::read(&mut window("Plan"), &before.ctx, &before.rules);
    assert!(read.is_ok());
    f.command().delete_range(0, 1_000).unwrap();
    f.capturer.write(before.seen, read, 110).unwrap();
    assert!(f.segments().is_empty(), "{:?}", f.segments());
}

#[test]
fn untagged_marks_are_counted_by_day() {
    let f = Fixture::on();
    let store = f.command();
    store.mark(100, None).unwrap();
    store.mark(200, Some("pricing")).unwrap();
    store.mark(300, None).unwrap();
    store.mark(5_000, None).unwrap();
    assert_eq!(store.untagged_marks(0, 1_000).unwrap(), [100, 300]);
}
