use std::io;

use brain_platform::dirs::Dirs;
use brain_screen::{Keys, Store};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use zeroize::Zeroizing;

use super::{marks_line, with_marks};

/// A key a test keeps itself.
pub(crate) struct TestKey;

impl Keys for TestKey {
    fn load(&self) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        Ok(Some(Zeroizing::new(vec![9; 32])))
    }
    fn store(&self, _: &[u8]) -> io::Result<()> {
        Ok(())
    }
}

/// A mark made at `at`, as the tray's command writes it.
pub(crate) fn mark(store: &Store, at: i64, tag: Option<&str>) {
    let sql = "INSERT INTO screen_marks (at, tag) VALUES (?1, ?2)";
    store
        .conn()
        .execute(sql, rusqlite::params![at, tag])
        .unwrap();
}

#[test]
fn the_due_reply_carries_the_untagged_marks_only() {
    let dir = tempfile::tempdir().unwrap();
    let dirs = Dirs::from_home(dir.path());
    let tz = TimeZone::UTC;
    let now: Timestamp = "2026-12-12T15:00:00Z".parse().unwrap();
    // No record: nothing to add to the reply.
    assert_eq!(marks_line(&dirs, now, &tz, &TestKey), None);
    let store = Store::open(&dirs, &TestKey).unwrap();
    let at = |s: &str| s.parse::<Timestamp>().unwrap().as_second();
    mark(&store, at("2026-12-12T09:30:00Z"), None);
    mark(&store, at("2026-12-12T11:00:00Z"), Some("pricing"));
    let marks = marks_line(&dirs, now, &tz, &TestKey);
    let said = with_marks(Some("2 notes are due".into()), marks).unwrap();
    assert_eq!(
        said,
        "2 notes are due\n\n1 mark today has no tag (09:30): ask what it was for"
    );
}

#[test]
fn a_session_start_brief_carries_the_untagged_marks() {
    use brain_platform::clock::FixedClock;
    use brain_reflex::{Env, Point, Standing, TRACE_WAIT, fire_said};

    let home = tempfile::tempdir().unwrap();
    let dirs = Dirs::from_home(home.path());
    let now: Timestamp = "2026-12-12T15:00:00Z".parse().unwrap();
    mark(
        &Store::open(&dirs, &TestKey).unwrap(),
        now.as_second() - 60,
        None,
    );
    // The brief as a session start runs it, reading the record with a key of the test's own.
    let brief = Standing {
        name: "brief",
        point: Point::SessionStart,
        say: |cx| {
            crate::brief::say(cx, |data, now| {
                let dirs = Dirs::from_home(data.parent().unwrap());
                marks_line(&dirs, now, &TimeZone::UTC, &TestKey)
            })
        },
    };
    let env = Env {
        data: dirs.data.clone(),
        vault: home.path().join("vault"),
        me: "riley".into(),
        indexes: Vec::new(),
        clock: std::sync::Arc::new(FixedClock(now)),
        trace_wait: TRACE_WAIT,
    };
    let said = fire_said(
        Point::SessionStart,
        serde_json::json!({}),
        &[brief],
        &[],
        &env,
    );
    let said = said.unwrap().concat();
    assert!(
        said.contains("1 mark today has no tag (14:59): ask what it was for"),
        "{said}"
    );
}
