//! A person's delete of time, through `Hours::forget_here` and `forget_in_copies`: what it leaves of a span it cuts.

use brain_hours::{AppType, Hours, Segment, Signals, Source, Span, record};
use tempfile::TempDir;

use crate::spans::{MIN, hours, minutes, monday, span};

/// A delete in the record, then in its copies, as the screen store's does it.
pub(crate) fn forget(h: &Hours, start: i64, end: i64) -> anyhow::Result<()> {
    h.forget_here(start, end, i64::MAX)?;
    h.forget_in_copies(start, end, i64::MAX)
}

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
    forget(&h, monday() + 120 * MIN, monday() + 180 * MIN).unwrap();
    forget(&h, monday() + 30 * MIN, monday() + 60 * MIN).unwrap();
    let parts: Vec<(i64, i64)> = kept(&d).into_iter().map(|(_, s, e)| (s, e)).collect();
    assert_eq!(parts, [(0, 30), (60, 120), (180, 300)]);
    assert_eq!(minutes(&h, "a"), 210);
}

/// Five minutes of one app from Monday, read by the rules, which decide nothing of it.
fn read(h: &Hours) {
    let seg = Segment {
        uid: "s1".into(),
        bundle_id: "test.app".into(),
        title: "notes".into(),
        url: String::new(),
        started_at_ms: monday(),
        ended_at_ms: monday() + 5 * MIN,
        private: false,
        app_type: AppType::Other,
    };
    let directory = h.directory().unwrap();
    let none = |_| Ok(Signals::default());
    record(&seg, "seg:screen", &directory, h, monday() + DAY, none).unwrap();
}

const DAY: i64 = 24 * 60 * MIN;

fn parts(d: &TempDir) -> Vec<(i64, i64)> {
    kept(d).into_iter().map(|(_, s, e)| (s, e)).collect()
}

#[test]
fn a_delete_before_the_first_reading_keeps_both_sides() {
    let (d, h) = hours();
    forget(&h, monday() + MIN, monday() + 2 * MIN).unwrap();
    read(&h);
    assert_eq!(parts(&d), [(0, 1), (2, 5)]);
}

/// The piece is read again here as the bridge reads a row whose source is still there. Whether a
/// reviewed week opened again is read again at all is a question the plan leaves open; this pins
/// only the naming of the parts when it is, and a screen segment deleted with its range is not
/// read again.
#[test]
fn a_reopened_week_is_read_around_its_delete() {
    let (d, h) = hours();
    read(&h);
    h.lock_week(monday(), monday() + DAY).unwrap();
    forget(&h, monday() + MIN, monday() + 2 * MIN).unwrap();
    assert_eq!(parts(&d), [(0, 5)]);
    assert!(h.reopen_ask(monday()).unwrap());
    let week = h.reopen_waiting().unwrap().unwrap();
    h.reopen_answer(week, true).unwrap();
    read(&h);
    assert_eq!(parts(&d), [(0, 1), (2, 5)]);
}

/// The person's move across the edge of a reviewed week: what is deleted in the open week goes,
/// and what lies in the reviewed one stays.
#[test]
fn a_delete_in_the_open_week_cuts_a_span_across_the_edge() {
    let (d, h) = hours();
    h.put_span(&span("move", -120, 120, Some("a"), Source::Person))
        .unwrap();
    h.lock_week(monday() - 7 * DAY, monday()).unwrap();
    forget(&h, monday() + 60 * MIN, monday() + 120 * MIN).unwrap();
    assert_eq!(parts(&d), [(-120, 60)]);
}

/// The person's move across the edge of a reviewed week, a delete across that edge too: only
/// the open week's part of the delete goes, whichever side was reviewed.
#[test]
fn a_delete_across_the_edge_takes_only_the_open_week() {
    for (reviewed, left) in [
        (-7 * DAY, [(-120, 0), (60, 120)]),
        (0, [(-120, -60), (0, 120)]),
    ] {
        let (d, h) = hours();
        h.put_span(&span("move", -120, 120, Some("a"), Source::Person))
            .unwrap();
        h.lock_week(monday() + reviewed, monday() + 8 * DAY)
            .unwrap();
        forget(&h, monday() - 60 * MIN, monday() + 60 * MIN).unwrap();
        assert_eq!(parts(&d), left, "reviewed {reviewed}");
    }
}

/// A move from one week to the week after next, the week between reviewed: a delete over the
/// whole move leaves it, since what the person said of that week stays.
#[test]
fn a_delete_over_a_reviewed_week_keeps_the_span_around_it() {
    let (d, h) = hours();
    let week = 7 * 24 * 60;
    h.put_span(&span(
        "move",
        60 - week,
        60 + week,
        Some("a"),
        Source::Person,
    ))
    .unwrap();
    h.lock_week(monday(), monday() + 8 * DAY).unwrap();
    forget(&h, monday() - 7 * DAY, monday() + 14 * DAY).unwrap();
    assert_eq!(parts(&d), [(60 - week, 60 + week)]);
}

/// A cut of no keys changes nothing, so it takes no wait for a record another writer holds.
#[test]
fn a_cut_of_no_keys_waits_for_no_writer() {
    let (d, h) = hours();
    let holder = rusqlite::Connection::open(d.path().join("brain.db")).unwrap();
    holder.execute_batch("BEGIN EXCLUSIVE").unwrap();
    h.forget_keys(&[], 0, i64::MAX).unwrap();
}

/// A cut by key takes only the spans of those keys inside its range, clipping one across its
/// start: what lies before or after it, or under another key, stays.
#[test]
fn a_second_cut_takes_only_what_is_in_from_and_to() {
    let (d, h) = hours();
    for (key, from, to) in [
        ("k:1", 0, 30),
        ("k:2", 60, 90),
        ("k:3", 120, 150),
        ("k:4", 40, 70),
    ] {
        h.put_span(&span(key, from, to, Some("a"), Source::Rules))
            .unwrap();
    }
    h.put_span(&span("j:1", 60, 90, Some("a"), Source::Rules))
        .unwrap();
    // A key the filter's `k` begins, but not as `k` and then `:`.
    h.put_span(&span("k0:1", 95, 100, Some("a"), Source::Rules))
        .unwrap();
    let keys = ["k".to_string()];
    h.forget_keys(&keys, monday() + 50 * MIN, monday() + 120 * MIN)
        .unwrap();
    let left: Vec<_> = kept(&d);
    let want = [
        ("k:1", 0, 30),
        ("k:4", 40, 50),
        ("j:1", 60, 90),
        ("k0:1", 95, 100),
        ("k:3", 120, 150),
    ];
    assert_eq!(left, want.map(|(k, s, e)| (k.to_string(), s, e)));
}

/// A cut of no time takes no wait for a record another writer holds either.
#[test]
fn a_cut_of_no_time_waits_for_no_writer() {
    let (d, h) = hours();
    let holder = rusqlite::Connection::open(d.path().join("brain.db")).unwrap();
    holder.execute_batch("BEGIN EXCLUSIVE").unwrap();
    h.forget_keys(&["k".to_string()], 10, 10).unwrap();
}

/// The person puts 14:00 to 15:00 on a client, a delete takes 14:20 to 14:30, the person moves
/// 14:00 to 15:00 out of the count, and a delete takes 14:25 to 14:35: the time after the second
/// delete is the newer entry's, out, not the client's of the part the first delete left.
#[test]
fn a_delete_keeps_the_later_part_of_a_time_moved_again() {
    let (_, h) = hours();
    let at = |min: i64| monday() + min * MIN;
    h.move_range(at(600), at(660), Some("a"), 1).unwrap();
    forget(&h, at(620), at(630)).unwrap();
    h.move_range(at(600), at(660), None, 2).unwrap();
    forget(&h, at(625), at(635)).unwrap();
    assert_eq!(minutes(&h, "a"), 0);
    assert_eq!(h.day_totals(monday()).unwrap().active_minutes, 0);
}

/// A piece a reading put back whole beside the later part a cut left of it, then cut again: one
/// row keeps the time after the range, the one the sweep counts, so a reading of it again
/// rewrites the one row. Each of the two is its client and when it was written.
type Piece = (Option<&'static str>, i64);
fn split_beside(whole: Piece, part: Piece) -> Vec<(String, i64, i64, Option<String>)> {
    let (d, h) = hours();
    let put = |key: &str, from, to, (client, written_at_ms): Piece| {
        let span = Span {
            written_at_ms,
            ..span(key, from, to, client, Source::Rules)
        };
        h.put_span(&span).unwrap();
    };
    put("k:1:after", 60, 100, part);
    put("k:1", 0, 100, whole);
    forget(&h, monday() + 40 * MIN, monday() + 60 * MIN).unwrap();
    let conn = rusqlite::Connection::open(d.path().join("brain.db")).unwrap();
    let mut stmt = conn
        .prepare("SELECT key, start_ms, end_ms, client_id FROM hour_spans ORDER BY start_ms")
        .unwrap();
    let rows = stmt
        .query_map([], |r| {
            let (s, e): (i64, i64) = (r.get(1)?, r.get(2)?);
            Ok((
                r.get(0)?,
                (s - monday()) / MIN,
                (e - monday()) / MIN,
                r.get(3)?,
            ))
        })
        .unwrap();
    rows.map(Result::unwrap).collect()
}

/// The piece put back whole is the newer: its time after the range is written over the older
/// part, which goes.
#[test]
fn a_cut_writes_a_newer_later_part_over_an_older_one() {
    let a = Some("a".to_string());
    let want = [("k:1", 0, 40, a.clone()), ("k:1:after", 60, 100, a)];
    assert_eq!(
        split_beside((Some("a"), 2), (Some("b"), 1)),
        want.map(|(k, s, e, c)| (k.to_string(), s, e, c))
    );
}

/// The part is the newer: it keeps the time after the range, and the older piece adds none.
#[test]
fn a_cut_leaves_a_newer_later_part_in_place() {
    let (a, b) = (Some("a".to_string()), Some("b".to_string()));
    let want = [("k:1", 0, 40, a), ("k:1:after", 60, 100, b)];
    assert_eq!(
        split_beside((Some("a"), 1), (Some("b"), 2)),
        want.map(|(k, s, e, c)| (k.to_string(), s, e, c))
    );
}

/// The piece put back whole is the newer but on nobody: the older part on a client is what the
/// sweep counts, so it stays.
#[test]
fn a_cut_leaves_a_later_part_on_a_client_over_a_newer_one_on_nobody() {
    let b = Some("b".to_string());
    let want = [("k:1", 0, 40, None), ("k:1:after", 60, 100, b)];
    assert_eq!(
        split_beside((None, 2), (Some("b"), 1)),
        want.map(|(k, s, e, c)| (k.to_string(), s, e, c))
    );
}
