use std::io;

use brain_platform::dirs::Dirs;
use brain_screen::{Keys, Store};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use zeroize::Zeroizing;

use super::due_with_marks;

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
    let reply = "2 notes are due".to_string();
    // No record: the reply is as it was.
    assert_eq!(
        due_with_marks(reply.clone(), &dirs, now, &tz, &TestKey),
        reply
    );

    let store = Store::open(&dirs, &TestKey).unwrap();
    let at = |s: &str| s.parse::<Timestamp>().unwrap().as_second();
    mark(&store, at("2026-12-12T09:30:00Z"), None);
    mark(&store, at("2026-12-12T11:00:00Z"), Some("pricing"));
    let said = due_with_marks(reply.clone(), &dirs, now, &tz, &TestKey);
    assert_eq!(
        said,
        "2 notes are due\n1 mark today has no tag (09:30): ask what it was for"
    );
    assert!(
        !said.contains("11:00"),
        "a tagged mark is not raised: {said}"
    );
}
