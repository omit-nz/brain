//! The capture's writes: a sample at a time, through the store, with a connection of the test's own
//! to count what was kept.

use brain_hours::Directory;
use brain_platform::screen::{FakeProbe, Frontmost, Privacy};
use brain_screen::{Capturer, Gated, Kind, LONGEST_SECS, Never, Store, read};
use rusqlite::{Connection, params};

use crate::store::{Opened, TestKeys, open, raw};

fn directory() -> anyhow::Result<Directory> {
    Ok(Directory::default())
}

struct Fixture {
    o: Opened,
    capturer: Capturer,
}

impl Fixture {
    /// A store turned on, as the person's yes leaves it.
    fn on() -> Fixture {
        let o = open();
        o.store.set_enabled(true).unwrap();
        let capturer = Capturer::new(Store::open(&o.dirs, &o.keys).unwrap());
        Fixture { o, capturer }
    }

    /// A second door to the same store, as a `brain screen` command opens it.
    fn command(&self) -> &Store {
        &self.o.store
    }

    fn keys(&self) -> &TestKeys {
        &self.o.keys
    }

    fn tick(&mut self, probe: &mut FakeProbe, now: i64, tray: bool) {
        let before = self.capturer.before(now, tray, &directory()).unwrap();
        let read = read(probe, &before.ctx, &before.rules);
        self.capturer.write(before.seen, read, now).unwrap();
    }

    fn sql(&self) -> Connection {
        raw(&self.o)
    }

    fn mark(&self, at: i64, tag: Option<&str>) {
        self.sql()
            .execute(
                "INSERT INTO screen_marks (at, tag) VALUES (?1, ?2)",
                params![at, tag],
            )
            .unwrap();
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

    fn stretch_ids(&self) -> Vec<Option<i64>> {
        let conn = self.sql();
        let mut st = conn
            .prepare("SELECT stretch_id FROM screen_segments ORDER BY id")
            .unwrap();
        st.query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    fn titles(&self) -> Vec<String> {
        let conn = self.sql();
        let mut st = conn
            .prepare("SELECT title FROM screen_segments ORDER BY id")
            .unwrap();
        st.query_map([], |r| r.get(0))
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
    f.mark(115, None);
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
    f.mark(105, None);
    f.tick(&mut password(), 110, true);
    assert_eq!(f.segments(), [(100, None, true, false)]);
    assert_eq!(f.titles(), [""], "a gated window keeps its times only");
    assert_eq!(f.outcomes(), [Some("gated".to_string())]);
}

#[test]
fn pause_holds_inside_the_write_transaction() {
    let mut f = Fixture::on();
    let before = f.capturer.before(100, true, &directory()).unwrap();
    let read = read(&mut window("Plan"), &before.ctx, &before.rules);
    assert!(read.is_ok());
    f.command().pause(101, 1_000, "person").unwrap();
    f.capturer.write(before.seen, read, 100).unwrap();
    assert!(f.segments().is_empty());
}

#[test]
fn a_pause_with_no_end_stops_capture() {
    let mut f = Fixture::on();
    f.tick(&mut window("Plan"), 100, true);
    f.sql()
        .execute(
            "INSERT INTO screen_pauses (started_at, ended_at, reason) VALUES (105, NULL, 'person')",
            [],
        )
        .unwrap();
    let mut probe = window("Plan");
    f.tick(&mut probe, 110, true);
    assert!(probe.calls.borrow().is_empty(), "{:?}", probe.calls);
    assert_eq!(f.segments(), [(100, Some(110), false, false)]);
    f.command().resume(115).unwrap();
    f.tick(&mut window("Plan"), 120, true);
    assert_eq!(f.segments().len(), 2);
}

#[test]
fn a_delete_mid_sample_leaves_no_row() {
    let mut f = Fixture::on();
    f.tick(&mut window("Plan"), 100, true);
    let before = f.capturer.before(110, true, &directory()).unwrap();
    let read = read(&mut window("Plan"), &before.ctx, &before.rules);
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
    let read = read(&mut window("Plan"), &before.ctx, &before.rules);
    assert!(read.is_ok());
    f.command().delete_range(0, 1_000).unwrap();
    f.capturer.write(before.seen, read, 110).unwrap();
    assert!(f.segments().is_empty(), "{:?}", f.segments());
}

#[test]
fn a_title_is_one_window_by_what_is_kept_of_it() {
    // Two codes in one window's title scrub to one title: one segment, kept scrubbed.
    let mut f = Fixture::on();
    f.tick(&mut window("Your verification code is 482913"), 100, true);
    f.tick(&mut window("Your verification code is 771204"), 110, true);
    assert_eq!(f.segments(), [(100, None, false, false)]);
    assert_eq!(f.titles(), ["Your verification code is [CODE]"]);
}

#[test]
fn untagged_marks_are_counted_by_day() {
    let f = Fixture::on();
    f.mark(100, None);
    f.mark(200, Some("pricing"));
    f.mark(300, None);
    f.mark(5_000, None);
    let store = Store::open(&f.o.dirs, f.keys()).unwrap();
    assert_eq!(store.untagged_marks(0, 1_000).unwrap(), [100, 300]);
}

#[test]
fn a_delete_between_samples_starts_capture_afresh() {
    let mut f = Fixture::on();
    f.tick(&mut window("Plan"), 100, true);
    f.command().delete_range(0, 1_000).unwrap();
    f.tick(&mut window("Plan"), 110, true);
    assert_eq!(f.segments(), [(110, None, false, false)]);
}

#[test]
fn a_stretch_past_its_longest_is_a_segment_of_its_own() {
    let mut f = Fixture::on();
    let mut at = 100;
    while at <= 100 + LONGEST_SECS + 20 {
        f.tick(&mut window("Plan"), at, true);
        at += 10;
    }
    f.tick(&mut window("Mail"), at, true);
    let ids: Vec<i64> = f.stretch_ids().into_iter().flatten().collect();
    assert_eq!(ids.len(), 3, "{:?}", f.segments());
    assert!(
        ids[0] != ids[1] && ids[1] != ids[2] && ids[0] != ids[2],
        "{ids:?}"
    );
}

#[test]
fn a_gap_ends_the_segment_at_the_last_sample() {
    let mut f = Fixture::on();
    f.tick(&mut window("Plan"), 100, true);
    f.tick(&mut window("Plan"), 110, true);
    f.tick(&mut window("Plan"), 500, true);
    assert_eq!(f.segments()[0], (100, Some(110), false, false));
}

#[test]
fn a_changed_window_writes_nothing() {
    let mut f = Fixture::on();
    f.tick(&mut window("Plan"), 100, true);
    let before = f.capturer.before(110, true, &directory()).unwrap();
    f.capturer
        .write(before.seen, Err(Gated::Changed), 110)
        .unwrap();
    assert_eq!(f.segments(), [(100, None, false, false)]);
}

#[test]
fn a_never_made_mid_sample_holds_over_it() {
    let mut f = Fixture::on();
    let before = f.capturer.before(100, true, &directory()).unwrap();
    let read = read(&mut window("Plan"), &before.ctx, &before.rules);
    assert!(read.is_ok());
    let never = Never {
        kind: Kind::App,
        key: app().bundle_id,
        names: Vec::new(),
    };
    f.command().set_never(&never).unwrap();
    f.capturer.write(before.seen, read, 100).unwrap();
    assert!(f.segments().is_empty());
}

#[test]
fn a_failed_write_leaves_the_capturer_as_the_store_is() {
    let mut f = Fixture::on();
    f.tick(&mut window("Plan"), 100, true);
    let refuse = "CREATE TRIGGER refuse BEFORE INSERT ON screen_segments
                  BEGIN SELECT RAISE(ABORT, 'refused'); END;";
    f.sql().execute_batch(refuse).unwrap();
    // The write closes the open row and fails to open the next: all of it rolls back.
    let before = f.capturer.before(110, true, &directory()).unwrap();
    let read = read(&mut window("Mail"), &before.ctx, &before.rules);
    assert!(f.capturer.write(before.seen, read, 110).is_err());
    f.sql().execute_batch("DROP TRIGGER refuse").unwrap();
    f.tick(&mut window("Plan"), 120, true);
    let open = f.segments().iter().filter(|s| s.1.is_none()).count();
    assert_eq!(open, 1, "{:?}", f.segments());
    // The stretch the failed write gave Mail was never written: no window is given it again.
    f.tick(&mut window("Notes"), 130, true);
    f.tick(&mut window("Mail"), 140, true);
    let ids: Vec<i64> = f.stretch_ids().into_iter().flatten().collect();
    assert_ne!(ids[ids.len() - 2], ids[ids.len() - 1], "{ids:?}");
}

/// Reads a sample's window, then lets `between` change the store before the write.
fn held_over(f: &mut Fixture, probe: &mut FakeProbe, between: impl FnOnce(&Fixture)) {
    let before = f.capturer.before(100, true, &directory()).unwrap();
    let read = read(probe, &before.ctx, &before.rules);
    assert!(read.is_ok());
    between(f);
    f.capturer.write(before.seen, read, 100).unwrap();
}

#[test]
fn a_changed_never_row_holds_over_the_sample() {
    let mut f = Fixture::on();
    let client = |names: &[&str]| Never {
        kind: Kind::Client,
        key: "c-9".into(),
        names: names.iter().map(|n| n.to_string()).collect(),
    };
    f.command().set_never(&client(&["Kowhai Freight"])).unwrap();
    held_over(&mut f, &mut window("Plan"), |f| {
        let more = client(&["Kowhai Freight", "Plan"]);
        f.command().set_never(&more).unwrap();
    });
    assert!(f.segments().is_empty());
}

#[test]
fn a_sensitive_entry_turned_off_holds_over_the_sample() {
    let mut f = Fixture::on();
    let on = "INSERT INTO sensitive_on (kind, key) VALUES ('app', ?1)";
    f.sql().execute(on, [crate::mail()]).unwrap();
    held_over(&mut f, &mut crate::probe(crate::mail()), |f| {
        let off = "DELETE FROM sensitive_on WHERE key = ?1";
        f.sql().execute(off, [crate::mail()]).unwrap();
    });
    assert!(f.segments().is_empty());
}

#[test]
fn a_delete_of_an_earlier_stretch_gives_its_id_to_no_other_window() {
    let mut f = Fixture::on();
    f.tick(&mut window("Plan"), 100, true);
    f.tick(&mut window("Mail"), 110, true);
    // A gated window holds no stretch, so the newest stretch is the one the delete takes.
    f.tick(&mut password(), 120, true);
    f.command().delete_range(110, 119).unwrap();
    f.tick(&mut window("Notes"), 130, true);
    f.tick(&mut window("Mail"), 140, true);
    let ids: Vec<i64> = f.stretch_ids().into_iter().flatten().collect();
    assert_eq!(ids.len(), 3, "{:?} {ids:?}", f.segments());
    assert_ne!(ids[1], ids[2], "Notes and Mail share a stretch: {ids:?}");
}
