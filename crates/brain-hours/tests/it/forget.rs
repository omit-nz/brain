//! A person's delete of time, through `Hours::forget`: what it leaves of a span it cuts.

use brain_hours::Source;
use tempfile::TempDir;

use crate::spans::{MIN, hours, minutes, monday, span};

/// Each span of the record in `d`: its key, start and end in minutes from Monday.
fn kept(d: &TempDir) -> Vec<(String, i64, i64)> {
    let conn = rusqlite::Connection::open(d.path().join("brain.db")).unwrap();
    let mut stmt = conn
        .prepare("SELECT key, start_ms, end_ms FROM hour_spans ORDER BY start_ms")
        .unwrap();
    let rows = stmt
        .query_map([], |r| {
            let (s, e): (i64, i64) = (r.get(1)?, r.get(2)?);
            Ok((r.get(0)?, (s - monday()) / MIN, (e - monday()) / MIN))
        })
        .unwrap();
    rows.map(Result::unwrap).collect()
}

/// A delete inside the earlier part of a span another delete split keeps the later part.
#[test]
fn a_second_delete_keeps_the_later_part() {
    let (d, h) = hours();
    h.put_span(&span("k", 0, 300, Some("a"), Source::Rules))
        .unwrap();
    h.forget(monday() + 120 * MIN, monday() + 180 * MIN)
        .unwrap();
    h.forget(monday() + 30 * MIN, monday() + 60 * MIN).unwrap();
    let parts: Vec<(i64, i64)> = kept(&d).into_iter().map(|(_, s, e)| (s, e)).collect();
    assert_eq!(parts, [(0, 30), (60, 120), (180, 300)]);
    assert_eq!(minutes(&h, "a"), 210);
}
