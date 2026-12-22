use brain_hours::{Accuracy, AppType, Client, Hours, Put, Rule, Source, Span, Stretch, Switch};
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
    let dir = crate::data();
    let h = Hours::open_in(dir.path(), tz()).unwrap();
    h.set_switch(Switch::On).unwrap();
    for (id, name) in [("a", "Acme"), ("b", "Bolt")] {
        h.client_add(&Client {
            id: id.into(),
            name: name.into(),
            active: true,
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

/// A reviewed week is the week of a date, so it is the same week after the computer's clock moves
/// to another time zone: Monday 04:00 there is another instant.
#[test]
fn a_reviewed_week_stays_reviewed_in_another_zone() {
    let (dir, h) = hours();
    // Wednesday, well inside the week in any zone.
    let wednesday = 2 * 24 * 60;
    let inside = span("k", wednesday, wednesday + 10, Some("a"), Source::Person);
    h.week_asked(monday(), 1).unwrap();
    h.lock_week(monday(), 2).unwrap();
    assert!(h.reopen_ask(inside.start_ms).unwrap());
    drop(h);

    let berlin = TimeZone::get("Europe/Berlin").unwrap();
    let h = Hours::open_in(dir.path(), berlin).unwrap();
    assert_eq!(h.put_span(&inside).unwrap(), Put::Locked);
    assert!(h.week(inside.start_ms).unwrap().reviewed);
    // Asked about in one zone and answered in the other: the week asked about opens.
    let asked = h.reopen_waiting().unwrap().unwrap();
    h.reopen_answer(asked, true).unwrap();
    assert_eq!(h.put_span(&inside).unwrap(), Put::Written);
    // It was asked about, so the client first placed stays.
    let rules = span("r", wednesday, wednesday + 10, Some("a"), Source::Rules);
    h.put_span(&rules).unwrap();
    h.put_span(&Span {
        client_id: Some("b".into()),
        ..rules
    })
    .unwrap();
    assert_eq!(h.first_client("r").unwrap(), Some("a".into()));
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

/// What placed a span may be gone when it is read again (a session no longer kept, reading
/// sessions switched off): a reading that finds less leaves the span as it stands.
#[test]
fn a_weaker_reading_leaves_a_placed_span() {
    let (_d, h) = hours();
    let by = |client: Option<&str>, rule: Option<Rule>, source: Source| Span {
        rule,
        ..span("k", 0, 10, client, source)
    };
    let rules = |client, rule| by(client, rule, Source::Rules);
    h.put_span(&rules(Some("a"), Some(Rule::Repository)))
        .unwrap();
    // Nothing decides now, or a rule further down the order does.
    for weaker in [
        rules(None, None),
        rules(Some("b"), Some(Rule::Branch)),
        rules(Some("b"), Some(Rule::Title)),
    ] {
        assert_eq!(h.put_span(&weaker).unwrap(), Put::Kept);
        assert_eq!((minutes(&h, "a"), minutes(&h, "b")), (10, 0));
        assert_eq!(h.first_client("k").unwrap(), Some("a".into()));
    }
    // The same rule deciding otherwise, and a rule above it, are the machine's correction.
    let again = rules(Some("b"), Some(Rule::Repository));
    assert_eq!(h.put_span(&again).unwrap(), Put::Replaced);
    assert_eq!((minutes(&h, "a"), minutes(&h, "b")), (0, 10));
    let line = rules(Some("a"), Some(Rule::Line));
    assert_eq!(h.put_span(&line).unwrap(), Put::Replaced);
    assert_eq!((minutes(&h, "a"), minutes(&h, "b")), (10, 0));

    // A client no longer worked for holds nothing.
    let mut acme = Client {
        id: "a".into(),
        name: "Acme".into(),
        active: false,
    };
    h.client_add(&acme).unwrap();
    assert_eq!(h.put_span(&rules(None, None)).unwrap(), Put::Replaced);
    assert_eq!(h.first_client("k").unwrap(), None);
    // Nor does one that was removed.
    acme.active = true;
    h.client_add(&acme).unwrap();
    h.put_span(&line).unwrap();
    h.client_remove("a").unwrap();
    assert_eq!(h.put_span(&rules(None, None)).unwrap(), Put::Replaced);

    // Only the rules' own reading is held to this: the person's word replaces what it names.
    h.put_span(&rules(Some("b"), Some(Rule::Line))).unwrap();
    let person = by(None, None, Source::Person);
    assert_eq!(h.put_span(&person).unwrap(), Put::Replaced);
}

/// The app rule is last in the order: a span it placed is kept when nothing decides, and any
/// rule above it corrects it.
#[test]
fn the_app_rule_is_read_back_as_the_last_rule() {
    let (_d, h) = hours();
    let rules = |client: Option<&str>, rule| Span {
        rule,
        app_type: AppType::Other,
        ..span("k", 0, 10, client, Source::Rules)
    };
    h.put_span(&rules(Some("a"), Some(Rule::App))).unwrap();
    assert_eq!(h.put_span(&rules(None, None)).unwrap(), Put::Kept);
    assert_eq!((minutes(&h, "a"), minutes(&h, "b")), (10, 0));
    let title = rules(Some("b"), Some(Rule::Title));
    assert_eq!(h.put_span(&title).unwrap(), Put::Replaced);
    assert_eq!((minutes(&h, "a"), minutes(&h, "b")), (0, 10));
}

/// The app's time is read again once the app is a terminal or an editor: the capture and the
/// sign that placed it are still there to read. Time placed by what was typed, or by a title,
/// is kept through a change of kind and back, since what was typed may be gone.
#[test]
fn an_app_span_whose_app_is_now_a_terminal_is_read_again() {
    let (_d, h) = hours();
    let rules = |client: Option<&str>, rule, app_type| Span {
        rule,
        app_type,
        ..span("k", 0, 10, client, Source::Rules)
    };
    for now in [AppType::Terminal, AppType::Editor] {
        h.put_span(&rules(Some("a"), Some(Rule::App), AppType::Other))
            .unwrap();
        let again = rules(None, None, now);
        assert_eq!(h.put_span(&again).unwrap(), Put::Replaced, "{now:?}");
        assert_eq!(minutes(&h, "a"), 0, "{now:?}");
    }
    for (rule, was, now) in [
        (Rule::Repository, AppType::Terminal, AppType::Other),
        (Rule::Line, AppType::Editor, AppType::Browser),
        (Rule::Title, AppType::Other, AppType::Terminal),
    ] {
        h.put_span(&rules(Some("a"), Some(rule), was)).unwrap();
        for app_type in [now, was] {
            let again = rules(None, None, app_type);
            assert_eq!(h.put_span(&again).unwrap(), Put::Kept, "{rule:?}");
            assert_eq!(minutes(&h, "a"), 10, "{rule:?}");
        }
    }
}

/// Time the person placed on a client since removed is theirs to place again, not a client
/// with no name.
#[test]
fn a_removed_clients_time_is_unassigned() {
    let (_d, h) = hours();
    h.put_span(&span("p", 0, 10, Some("a"), Source::Person))
        .unwrap();
    h.put_span(&span("i", 20, 30, Some("b"), Source::Import))
        .unwrap();
    h.client_remove("a").unwrap();
    let day = h.day_totals(monday()).unwrap();
    let names: Vec<&str> = day.clients.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Bolt"]);
    assert_eq!((day.unassigned_minutes, day.active_minutes), (10, 20));
    let stretches = h.week(monday()).unwrap().unassigned;
    assert_eq!(stretches.len(), 1);
    assert_eq!(stretches[0].start_ms, monday());
}

const WEEK: i64 = 7 * 24 * 60;

/// A span that starts before a reviewed week and ends after it lies over it all the same.
#[test]
fn a_span_over_a_reviewed_week_is_refused() {
    let (_d, h) = hours();
    h.lock_week(monday() + WEEK * MIN, 1).unwrap();
    let over = span("k", 60, 2 * WEEK + 60, Some("a"), Source::Person);
    assert_eq!(h.put_span(&over).unwrap(), Put::Locked);
    assert_eq!(
        h.move_range(over.start_ms, over.end_ms, None, 2).unwrap(),
        Put::Locked
    );
    // The weeks either side are open.
    let before = span("b", 60, 120, Some("a"), Source::Person);
    assert_eq!(h.put_span(&before).unwrap(), Put::Written);
    let after = span(
        "a",
        2 * WEEK + 60,
        2 * WEEK + 120,
        Some("a"),
        Source::Person,
    );
    assert_eq!(h.put_span(&after).unwrap(), Put::Written);
}

/// The person's yes is to the week their window named, whatever was asked for since.
#[test]
fn a_yes_opens_the_week_it_was_asked_about() {
    let (_d, h) = hours();
    let next = monday() + WEEK * MIN;
    h.lock_week(monday(), 1).unwrap();
    h.lock_week(next, 1).unwrap();
    assert!(h.reopen_ask(monday()).unwrap());
    let shown = h.reopen_waiting().unwrap().unwrap();
    // Another week is asked for while the window is open.
    assert!(h.reopen_ask(next).unwrap());
    let later = h.reopen_waiting().unwrap().unwrap();
    assert_ne!(shown, later);

    h.reopen_answer(shown, true).unwrap();
    assert!(!h.week(monday()).unwrap().reviewed);
    assert!(h.week(next).unwrap().reviewed);
    // The other week still waits for its own window.
    assert_eq!(h.reopen_waiting().unwrap(), Some(later));
    h.reopen_answer(later, false).unwrap();
    assert!(h.week(next).unwrap().reviewed);
    assert_eq!(h.reopen_waiting().unwrap(), None);
}

/// Removing a client is the one way to take back a wrong domain or sign: what the rules placed
/// on it is unplaced there and then, so adding the client again before the next reading does
/// not keep it.
#[test]
fn a_removed_client_keeps_nothing_when_added_again() {
    let (_d, h) = hours();
    let web = |key: &str, at: i64, client: Option<&str>, rule: Option<Rule>| Span {
        rule,
        ..span(key, at, at + 10, client, Source::Rules)
    };
    let acme = Client {
        id: "a".into(),
        name: "Acme".into(),
        active: true,
    };
    h.put_span(&web("open", 0, Some("a"), Some(Rule::Web)))
        .unwrap();
    h.put_span(&web("reviewed", WEEK, Some("a"), Some(Rule::Web)))
        .unwrap();
    h.put_span(&span("said", 30, 40, Some("a"), Source::Person))
        .unwrap();
    h.lock_week(monday() + WEEK * MIN, 1).unwrap();

    h.client_remove("a").unwrap();
    h.client_add(&acme).unwrap();
    // The reading again finds nothing for the site, now that its domain went with the client.
    assert_eq!(
        h.put_span(&web("open", 0, None, None)).unwrap(),
        Put::Replaced
    );
    assert_eq!(minutes(&h, "a"), 10, "the person's own word stays");
    // A reviewed week is as the person left it.
    let reviewed = h.day_totals(monday() + WEEK * MIN).unwrap();
    assert_eq!(reviewed.clients[0].client_id, "a");
}

/// A removal is one change: where the client cannot be taken off the list, its time stays on it.
#[test]
fn a_removal_that_fails_leaves_the_time_placed() {
    let (d, h) = hours();
    h.put_span(&Span {
        rule: Some(Rule::Web),
        ..span("open", 0, 10, Some("a"), Source::Rules)
    })
    .unwrap();
    rusqlite::Connection::open(d.path().join("brain.db"))
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER stays BEFORE DELETE ON clients BEGIN
                 SELECT RAISE(ABORT, 'it stays');
             END;",
        )
        .unwrap();
    assert!(h.client_remove("a").is_err());
    assert_eq!(minutes(&h, "a"), 10);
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
    // Windows removes no file a connection holds.
    drop(h);
    std::fs::remove_file(d.path().join("brain.db")).unwrap();
    std::fs::create_dir(d.path().join("brain.db")).unwrap();
    assert!(Hours::open_in(d.path(), tz()).is_err());
}

#[test]
fn forget_leaves_locked() {
    let (_d, h) = hours();
    h.put_span(&span("k1", 0, 30, Some("a"), Source::Rules))
        .unwrap();
    h.lock_week(monday(), 1).unwrap();
    h.forget(monday(), monday() + 30 * MIN).unwrap();
    assert_eq!(minutes(&h, "a"), 30);
}

#[test]
fn forget_trims_partial() {
    let (_d, h) = hours();
    h.put_span(&span("k1", 0, 60, Some("a"), Source::Rules))
        .unwrap();
    h.put_span(&span("k2", 100, 110, Some("a"), Source::Rules))
        .unwrap();
    h.put_span(&span("k3", 200, 300, Some("b"), Source::Rules))
        .unwrap();
    h.forget(monday() + 50 * MIN, monday() + 250 * MIN).unwrap();
    // k1 keeps 50, k2 goes, k3 keeps 50.
    assert_eq!((minutes(&h, "a"), minutes(&h, "b")), (50, 50));
    // A span around the range keeps both sides.
    h.put_span(&span("k4", 400, 500, Some("a"), Source::Rules))
        .unwrap();
    h.forget(monday() + 420 * MIN, monday() + 430 * MIN)
        .unwrap();
    assert_eq!(minutes(&h, "a"), 140);
}

#[test]
fn accuracy_counts_against_first_client() {
    let (_d, h) = hours();
    let put = |s: Span| h.put_span(&s).unwrap();
    put(span("k1", 0, 10, Some("a"), Source::Rules));
    put(span("k2", 10, 20, None, Source::Rules));
    put(span("k3", 20, 30, Some("b"), Source::Rules));
    let week = h.week(monday() + 5 * MIN).unwrap();
    assert_eq!(week.start_ms, monday());
    assert!(!week.reviewed);
    let accuracy = |attributed, moved, unassigned, active| Accuracy {
        attributed_minutes: attributed,
        moved_minutes: moved,
        unassigned_minutes: unassigned,
        active_minutes: active,
    };
    assert_eq!(week.accuracy, accuracy(20, 0, 10, 30));
    assert_eq!(
        week.unassigned,
        vec![Stretch {
            start_ms: monday() + 10 * MIN,
            end_ms: monday() + 20 * MIN,
            app_type: AppType::Terminal,
        }]
    );

    // Four of Acme's minutes were Bolt's, and five of Bolt's were nobody's: nine moved.
    put(span("p1", 0, 4, Some("b"), Source::Person));
    put(Span {
        out: true,
        ..span("p2", 20, 25, Some("b"), Source::Person)
    });
    // Placing what the machine left unassigned is not a move, and the machine still left it.
    put(span("p3", 10, 15, Some("a"), Source::Person));
    // The same client from another source moves nothing.
    put(span("i1", 25, 30, Some("b"), Source::Import));
    // Time the machine saw nothing in is not its to get right.
    put(span("p4", 40, 50, Some("a"), Source::Person));
    let week = h.week(monday()).unwrap();
    assert_eq!(week.accuracy, accuracy(20, 9, 10, 30));
    assert_eq!(
        week.unassigned,
        vec![Stretch {
            start_ms: monday() + 15 * MIN,
            end_ms: monday() + 20 * MIN,
            app_type: AppType::Terminal,
        }]
    );
    assert_eq!(week.days.len(), 7);
    assert_eq!(week.days[0].0, monday());
    assert_eq!(week.days[0].1, h.day_totals(monday()).unwrap());

    // Once the week is asked about, the first client stays: a later rewrite by the rules is a move.
    h.week_asked(monday(), 1).unwrap();
    put(span("k1", 0, 10, Some("b"), Source::Rules));
    assert_eq!(h.week(monday()).unwrap().accuracy, accuracy(20, 15, 10, 30));
    h.lock_week(monday(), 2).unwrap();
    assert!(h.week(monday()).unwrap().reviewed);
}

#[test]
fn unassigned_stretches_join_across_pieces_of_one_kind() {
    let (_d, h) = hours();
    let put = |s: Span| h.put_span(&s).unwrap();
    put(span("k1", 0, 5, None, Source::Rules));
    put(span("k2", 5, 10, None, Source::Rules));
    put(Span {
        app_type: AppType::Browser,
        ..span("k3", 10, 12, None, Source::Rules)
    });
    put(span("k4", 13, 14, None, Source::Rules));
    // Two unassigned spans over one minute: the kind is the newer one's.
    put(Span {
        app_type: AppType::Browser,
        written_at_ms: 5,
        ..span("k5", 13, 14, None, Source::Rules)
    });
    // The same kind after a gap is its own stretch.
    put(span("k6", 16, 17, None, Source::Rules));
    // Across 04:00, where one day's sweep ends and the next begins, it is still one stretch.
    put(span("k7", 24 * 60 - 5, 24 * 60 + 5, None, Source::Rules));
    let stretch = |from: i64, to: i64, app_type| Stretch {
        start_ms: monday() + from * MIN,
        end_ms: monday() + to * MIN,
        app_type,
    };
    assert_eq!(
        h.week(monday()).unwrap().unassigned,
        vec![
            stretch(0, 10, AppType::Terminal),
            stretch(10, 12, AppType::Browser),
            stretch(13, 14, AppType::Browser),
            stretch(16, 17, AppType::Terminal),
            stretch(24 * 60 - 5, 24 * 60 + 5, AppType::Terminal),
        ]
    );
    assert_eq!(AppType::parse("editor"), AppType::Editor);
    assert_eq!(AppType::parse("chat"), AppType::Other);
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
    h.forget(monday() + 120 * MIN, monday() + 180 * MIN)
        .unwrap();
    h.forget(monday() + 30 * MIN, monday() + 60 * MIN).unwrap();
    let parts: Vec<(i64, i64)> = kept(&d).into_iter().map(|(_, s, e)| (s, e)).collect();
    assert_eq!(parts, [(0, 30), (60, 120), (180, 300)]);
    assert_eq!(minutes(&h, "a"), 210);
}
