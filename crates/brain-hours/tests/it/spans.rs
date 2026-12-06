use brain_hours::{AppType, Client, Hours, Put, Source, Span, Switch};
use brain_platform::clock::{day_start, week_start};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use tempfile::TempDir;

const MIN: i64 = 60_000;

fn tz() -> TimeZone {
    TimeZone::get("Pacific/Auckland").unwrap()
}

/// 04:00 on Monday 7 December 2026 in Auckland, a day start.
fn monday() -> i64 {
    day_start("2026-12-07T10:00:00+13:00".parse().unwrap(), &tz()).as_millisecond()
}

fn hours() -> (TempDir, Hours) {
    let dir = TempDir::new().unwrap();
    let h = Hours::open_in(dir.path(), tz()).unwrap();
    h.set_switch(Switch::On).unwrap();
    for (id, name) in [("a", "Acme"), ("b", "Bolt")] {
        h.client_add(&Client {
            id: id.into(),
            name: name.into(),
            active: true,
            no_ai: false,
        })
        .unwrap();
    }
    (dir, h)
}

fn span(key: &str, from_min: i64, to_min: i64, client: Option<&str>, source: Source) -> Span {
    Span {
        key: key.into(),
        start_ms: monday() + from_min * MIN,
        end_ms: monday() + to_min * MIN,
        client_id: client.map(String::from),
        project_id: None,
        out: false,
        app_type: AppType::Terminal,
        source,
        rule: None,
        written_at_ms: 0,
    }
}

fn minutes(h: &Hours, client: &str) -> u32 {
    let day = h.day_totals(monday()).unwrap();
    day.clients
        .iter()
        .find(|c| c.client_id == client)
        .map_or(0, |c| c.minutes)
}

#[test]
fn day_start_is_four_local() {
    let tz = tz();
    let at = |s: &str| -> Timestamp { s.parse().unwrap() };
    assert_eq!(
        day_start(at("2026-12-07T03:59:00+13:00"), &tz),
        at("2026-12-06T04:00:00+13:00")
    );
    assert_eq!(
        day_start(at("2026-12-07T04:00:00+13:00"), &tz),
        at("2026-12-07T04:00:00+13:00")
    );
    // Auckland moves its clocks at 02:00 on 27 September 2026: 04:00 is still the day start.
    assert_eq!(
        day_start(at("2026-09-27T12:00:00+13:00"), &tz),
        at("2026-09-27T04:00:00+13:00")
    );
    assert_eq!(
        week_start(at("2026-12-13T23:00:00+13:00"), &tz),
        at("2026-12-07T04:00:00+13:00")
    );
    assert_eq!(
        week_start(at("2026-12-07T03:00:00+13:00"), &tz),
        at("2026-11-30T04:00:00+13:00")
    );
}

#[test]
fn nothing_counted_until_yes() {
    let (_d, h) = hours();
    h.set_switch(Switch::Off).unwrap();
    assert_eq!(
        h.put_span(&span("k", 0, 10, Some("a"), Source::Rules))
            .unwrap(),
        Put::Off
    );
    h.set_switch(Switch::On).unwrap();
    assert_eq!(minutes(&h, "a"), 0);
}

#[test]
fn put_span_inserts() {
    let (_d, h) = hours();
    assert_eq!(
        h.put_span(&span("k", 0, 10, Some("a"), Source::Rules))
            .unwrap(),
        Put::Written
    );
    assert_eq!(minutes(&h, "a"), 10);
    assert_eq!(h.first_client("k").unwrap(), Some("a".into()));
}

#[test]
fn put_span_replaces_by_key() {
    let (_d, h) = hours();
    h.put_span(&span("k", 0, 10, Some("a"), Source::Rules))
        .unwrap();
    assert_eq!(
        h.put_span(&span("k", 0, 20, Some("b"), Source::Rules))
            .unwrap(),
        Put::Replaced
    );
    assert_eq!((minutes(&h, "a"), minutes(&h, "b")), (0, 20));
}

#[test]
fn put_span_refuses_a_locked_week() {
    let (_d, h) = hours();
    h.lock_week(monday(), 1).unwrap();
    assert_eq!(
        h.put_span(&span("k", 0, 10, Some("a"), Source::Person))
            .unwrap(),
        Put::Locked
    );
    assert_eq!(minutes(&h, "a"), 0);
}

#[test]
fn first_client_frozen_once_asked() {
    let (_d, h) = hours();
    h.put_span(&span("k", 0, 10, Some("a"), Source::Rules))
        .unwrap();
    // A late signal before the week is asked is the machine's own correction.
    h.put_span(&span("k", 0, 10, Some("b"), Source::Rules))
        .unwrap();
    assert_eq!(h.first_client("k").unwrap(), Some("b".into()));
    h.week_asked(monday(), 1).unwrap();
    h.put_span(&span("k", 0, 10, Some("a"), Source::Rules))
        .unwrap();
    assert_eq!(h.first_client("k").unwrap(), Some("b".into()));
    // A person's move never becomes the first client.
    h.put_span(&span("p", 20, 30, Some("a"), Source::Rules))
        .unwrap();
    h.put_span(&span("p", 20, 30, Some("b"), Source::Person))
        .unwrap();
    assert_eq!(h.first_client("p").unwrap(), Some("a".into()));
}

#[test]
fn union_counts_overlap_once() {
    let (_d, h) = hours();
    h.put_span(&span("k1", 0, 30, Some("a"), Source::Rules))
        .unwrap();
    h.put_span(&span("k2", 20, 40, Some("a"), Source::Rules))
        .unwrap();
    assert_eq!(minutes(&h, "a"), 40);
}

#[test]
fn import_wins_overlap_across_clients() {
    let (_d, h) = hours();
    h.put_span(&span("k1", 0, 60, Some("b"), Source::Rules))
        .unwrap();
    h.put_span(&span("i1", 10, 30, Some("a"), Source::Import))
        .unwrap();
    assert_eq!((minutes(&h, "a"), minutes(&h, "b")), (20, 40));
    let day = h.day_totals(monday()).unwrap();
    assert_eq!(day.active_minutes, 60);
}

#[test]
fn person_wins_over_all() {
    let (_d, h) = hours();
    h.put_span(&span("i1", 0, 30, Some("a"), Source::Import))
        .unwrap();
    h.put_span(&span("m1", 0, 30, Some("a"), Source::Model))
        .unwrap();
    h.put_span(&span("p1", 0, 30, Some("b"), Source::Person))
        .unwrap();
    assert_eq!((minutes(&h, "a"), minutes(&h, "b")), (0, 30));
}

#[test]
fn equal_sources_newest_wins() {
    let (_d, h) = hours();
    let mut old = span("k1", 0, 30, Some("a"), Source::Rules);
    old.written_at_ms = 1;
    let mut new = span("k2", 0, 30, Some("b"), Source::Rules);
    new.written_at_ms = 2;
    h.put_span(&new).unwrap();
    h.put_span(&old).unwrap();
    assert_eq!((minutes(&h, "a"), minutes(&h, "b")), (0, 30));
}

#[test]
fn out_counts_for_nobody() {
    let (_d, h) = hours();
    h.put_span(&span("k1", 0, 30, Some("a"), Source::Rules))
        .unwrap();
    let mut out = span("p1", 0, 10, None, Source::Person);
    out.out = true;
    h.put_span(&out).unwrap();
    let day = h.day_totals(monday()).unwrap();
    assert_eq!(minutes(&h, "a"), 20);
    assert_eq!((day.active_minutes, day.unassigned_minutes), (20, 0));
}

#[test]
fn unassigned_never_takes_assigned_time() {
    let (_d, h) = hours();
    h.put_span(&span("k1", 0, 30, Some("a"), Source::Rules))
        .unwrap();
    let mut late = span("k2", 10, 40, None, Source::Rules);
    late.written_at_ms = 9;
    h.put_span(&late).unwrap();
    let day = h.day_totals(monday()).unwrap();
    assert_eq!(minutes(&h, "a"), 30);
    assert_eq!((day.unassigned_minutes, day.active_minutes), (10, 40));
}

#[test]
fn day_totals_clips_an_import_across_four() {
    let (_d, h) = hours();
    // 03:00 to 05:00 Monday: one hour on Sunday's day, one on Monday's.
    h.put_span(&span("i1", -60, 60, Some("a"), Source::Import))
        .unwrap();
    assert_eq!(minutes(&h, "a"), 60);
    let sunday = h.day_totals(monday() - 24 * 60 * MIN).unwrap();
    assert_eq!(sunday.clients[0].minutes, 60);
}

#[test]
fn minutes_round_down_per_day() {
    let (_d, h) = hours();
    let mut s = span("k1", 0, 0, Some("a"), Source::Rules);
    s.end_ms = s.start_ms + 59_999;
    h.put_span(&s).unwrap();
    let mut t = span("k2", 10, 10, Some("a"), Source::Rules);
    t.end_ms = t.start_ms + 59_999;
    h.put_span(&t).unwrap();
    // 119.998 seconds is one whole minute, not zero and not two.
    assert_eq!(minutes(&h, "a"), 1);
}

#[test]
fn by_source_splits_a_clients_minutes() {
    let (_d, h) = hours();
    h.put_span(&span("k1", 0, 30, Some("a"), Source::Rules))
        .unwrap();
    h.put_span(&span("i1", 30, 40, Some("a"), Source::Import))
        .unwrap();
    let day = h.day_totals(monday()).unwrap();
    let a = day.clients.iter().find(|c| c.client_id == "a").unwrap();
    assert_eq!((a.name.as_str(), a.by_source), ("Acme", [30, 0, 0, 10]));
}

#[test]
fn hours_error_is_not_zero() {
    let (d, h) = hours();
    drop(h);
    let h = Hours::open_in(d.path(), tz()).unwrap();
    std::fs::remove_file(d.path().join("hours.db")).unwrap();
    std::fs::create_dir(d.path().join("hours.db")).unwrap();
    // The connection still holds the old file; a fresh one cannot open a folder.
    drop(h);
    assert!(Hours::open_in(d.path(), tz()).is_err());
}

#[test]
fn drop_unlocked_leaves_locked() {
    let (_d, h) = hours();
    h.put_span(&span("k1", 0, 30, Some("a"), Source::Rules))
        .unwrap();
    h.lock_week(monday(), 1).unwrap();
    h.drop_unlocked(monday(), monday() + 30 * MIN).unwrap();
    assert_eq!(minutes(&h, "a"), 30);
}

#[test]
fn drop_unlocked_trims_partial() {
    let (_d, h) = hours();
    h.put_span(&span("k1", 0, 60, Some("a"), Source::Rules))
        .unwrap();
    h.put_span(&span("k2", 100, 110, Some("a"), Source::Rules))
        .unwrap();
    h.put_span(&span("k3", 200, 300, Some("b"), Source::Rules))
        .unwrap();
    h.drop_unlocked(monday() + 50 * MIN, monday() + 250 * MIN)
        .unwrap();
    // k1 keeps 50, k2 goes, k3 keeps 50.
    assert_eq!((minutes(&h, "a"), minutes(&h, "b")), (50, 50));
    // A span around the range keeps both sides.
    h.put_span(&span("k4", 400, 500, Some("a"), Source::Rules))
        .unwrap();
    h.drop_unlocked(monday() + 420 * MIN, monday() + 430 * MIN)
        .unwrap();
    assert_eq!(minutes(&h, "a"), 140);
}
