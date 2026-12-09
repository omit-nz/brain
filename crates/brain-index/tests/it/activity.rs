use brain_index::activity::{Activity, NewSlip, Reported};
use brain_report::{Door, Event};
use jiff::Timestamp;
use jiff::civil::date;

fn store() -> (tempfile::TempDir, Activity) {
    let dir = tempfile::tempdir().unwrap();
    let a = Activity::open(&dir.path().join("activity.db")).unwrap();
    (dir, a)
}

#[test]
fn counts_add_up_by_day_kind_and_door() {
    let (_dir, a) = store();
    let (d1, d2) = (date(2026, 11, 25), date(2026, 11, 26));
    assert_eq!(a.send_from().unwrap(), None);
    a.count(d1, Event::Question, Some(Door::Cli)).unwrap();
    a.count(d1, Event::Question, Some(Door::Cli)).unwrap();
    a.count(d1, Event::Question, Some(Door::ClaudeCode))
        .unwrap();
    a.count(d1, Event::ErrorIndex, None).unwrap();
    a.count(d2, Event::Question, Some(Door::Cli)).unwrap();
    let mut day1 = a.day(d1).unwrap();
    day1.sort();
    assert_eq!(
        day1,
        vec![
            (Event::Question, Some(Door::ClaudeCode), 1),
            (Event::Question, Some(Door::Cli), 2),
            (Event::ErrorIndex, None, 1),
        ]
    );
    assert_eq!(
        a.day(d2).unwrap(),
        vec![(Event::Question, Some(Door::Cli), 1)]
    );
    assert_eq!(a.send_from().unwrap(), Some(d1));
}

#[test]
fn the_activity_store_is_private() {
    let (dir, a) = store();
    a.count(date(2026, 11, 25), Event::Question, None).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.path().join("activity.db"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0, "{mode:o}");
    }
    #[cfg(windows)]
    assert!(dir.path().join("activity.db").is_file());
}

#[test]
fn a_gap_is_logged_and_filled_once() {
    let (_dir, a) = store();
    let t1: jiff::Timestamp = "2026-11-25T01:00:00Z".parse().unwrap();
    let t2: jiff::Timestamp = "2026-11-25T02:00:00Z".parse().unwrap();
    a.log_gap(t1, Door::Cli, "who signs the lease", Some("clients"))
        .unwrap();
    a.log_gap(t2, Door::ClaudeCode, "what is the wifi password", None)
        .unwrap();
    let open = a.open_gaps(10).unwrap();
    assert_eq!(open.len(), 2);
    assert_eq!(open[0].query, "what is the wifi password", "newest first");
    assert_eq!(open[1].area.as_deref(), Some("clients"));
    assert_eq!(open[1].door, Door::Cli);
    a.fill_gap(open[1].id, t2).unwrap();
    a.fill_gap(open[1].id, t2).unwrap();
    let still = a.open_gaps(10).unwrap();
    assert_eq!(still.len(), 1);
    assert_eq!(a.filled_since(t1).unwrap(), 1);
}

#[test]
fn a_day_seen_off_holds_back_itself_and_every_day_before() {
    let (_dir, a) = store();
    a.count(date(2026, 11, 20), Event::Question, None).unwrap();
    a.off(date(2026, 11, 22)).unwrap();
    a.off(date(2026, 11, 21)).unwrap();
    assert_eq!(
        a.send_from().unwrap(),
        Some(date(2026, 11, 23)),
        "the latest off day holds"
    );
}

#[test]
fn a_withdrawn_gap_is_neither_open_nor_filled_and_keeps_its_id() {
    let dir = tempfile::tempdir().unwrap();
    let a = Activity::open(&dir.path().join("activity.db")).unwrap();
    let at: jiff::Timestamp = "2026-12-05T01:00:00Z".parse().unwrap();
    let day: jiff::civil::Date = "2026-12-05".parse().unwrap();
    let door = brain_report::Door::Cli;
    let logged = |a: &Activity, query| {
        let (id, _) = a.log_gap(at, door, query, None).unwrap();
        a.count(day, brain_report::Event::GapLogged, Some(door))
            .unwrap();
        id
    };
    let first = logged(&a, "first");
    a.withdraw_gap(first, day, door).unwrap();
    assert!(a.open_gaps(10).unwrap().is_empty());
    assert!(a.day(day).unwrap().is_empty());
    assert_eq!(a.filled_since(jiff::Timestamp::UNIX_EPOCH).unwrap(), 0);
    let second = logged(&a, "second");
    assert_ne!(first, second);
    // A recheck that read the first before it was taken back fills nothing.
    assert!(!a.fill_gap(first, at).unwrap());
    // A filled gap was a miss: it and its count stay.
    assert!(a.fill_gap(second, at).unwrap());
    a.withdraw_gap(second, day, door).unwrap();
    assert_eq!(a.filled_since(jiff::Timestamp::UNIX_EPOCH).unwrap(), 1);
    assert_eq!(a.day(day).unwrap().len(), 1);
}

#[test]
fn a_question_has_one_open_gap_whichever_door_asks() {
    let (_dir, a) = store();
    let at: jiff::Timestamp = "2026-12-07T01:00:00Z".parse().unwrap();
    let first = a
        .log_gap(at, Door::Cli, "who signs the lease", None)
        .unwrap();
    assert!(first.1);
    let again = a
        .log_gap(at, Door::ClaudeCode, " Who signs the lease ", None)
        .unwrap();
    assert_eq!(again, (first.0, false));
    assert_eq!(a.open_gaps(10).unwrap().len(), 1);
    // Asked again later, it is the newest gap once more, under the id it had: a recheck reads the
    // newest gaps only, and a question still being asked must stay among them.
    let later: jiff::Timestamp = "2026-12-07T02:00:00Z".parse().unwrap();
    let latest: jiff::Timestamp = "2026-12-07T03:00:00Z".parse().unwrap();
    a.log_gap(later, Door::Cli, "what is the wifi password", None)
        .unwrap();
    a.log_gap(latest, Door::ClaudeCode, "WHO SIGNS THE LEASE", None)
        .unwrap();
    let newest = a.open_gaps(1).unwrap().remove(0);
    assert_eq!((newest.id, newest.at), (first.0, latest));
    assert_eq!(newest.query, "who signs the lease");
    // A door whose clock is behind never moves it back.
    a.log_gap(at, Door::Cli, "who signs the lease", None)
        .unwrap();
    assert_eq!(a.open_gaps(1).unwrap()[0].at, latest);
    // Once it is filled, the same question unanswered is a new gap.
    assert!(a.fill_gap(first.0, at).unwrap());
    let after = a
        .log_gap(at, Door::Cli, "who signs the lease", None)
        .unwrap();
    assert!(after.1 && after.0 != first.0);
}

/// Another process may fill or take back the gap at any moment: a repeat still finds it open or
/// logs it anew, never neither.
#[test]
fn a_gap_closed_while_it_is_asked_again_is_open_or_new() {
    let (dir, a) = store();
    let at: jiff::Timestamp = "2026-12-07T01:00:00Z".parse().unwrap();
    let path = dir.path().join("activity.db");
    let closer = std::thread::spawn(move || {
        let b = Activity::open(&path).unwrap();
        for _ in 0..300 {
            for gap in b.open_gaps(1).unwrap() {
                b.fill_gap(gap.id, at).unwrap();
            }
        }
    });
    for _ in 0..300 {
        a.log_gap(at, Door::Cli, "who signs the lease", None)
            .unwrap();
    }
    closer.join().unwrap();
}

#[test]
fn an_activity_store_with_a_question_open_twice_keeps_its_first_gap() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("activity.db");
    {
        let old = rusqlite::Connection::open(&path).unwrap();
        for sql in [
            include_str!("../../migrations/activity/0001_activity.sql"),
            include_str!("../../migrations/activity/0002_sends.sql"),
            include_str!("../../migrations/activity/0003_misses.sql"),
        ] {
            old.execute_batch(sql).unwrap();
        }
        old.execute_batch(
            "INSERT INTO meta(key, value) VALUES ('schema_version', '3');
             INSERT INTO gaps(id, at, door, query, filled_at) VALUES
                (1, '2026-12-01T01:00:00Z', 'cli', 'who signs the lease', '2026-12-02T01:00:00Z'),
                (2, '2026-12-03T01:00:00Z', 'cli', 'who signs the lease', NULL),
                (3, '2026-12-04T01:00:00Z', 'claude_code', ' Who signs the lease', NULL),
                (4, '2026-12-07T01:00:00Z', 'other', 'who signs the lease', NULL),
                (5, '2026-12-06T01:00:00Z', 'cli', 'what is the wifi password', NULL);",
        )
        .unwrap();
    }
    let a = Activity::open(&path).unwrap();
    let open: Vec<i64> = a.open_gaps(10).unwrap().iter().map(|g| g.id).collect();
    assert_eq!(open, vec![2, 5]);
    // The one kept was last asked when its latest repeat was.
    assert_eq!(
        a.open_gaps(1).unwrap()[0].at.to_string(),
        "2026-12-07T01:00:00Z"
    );
    // The gaps closed as repeats were never filled, and the one that was keeps its time.
    let since: jiff::Timestamp = "2026-12-01T00:00:00Z".parse().unwrap();
    assert_eq!(a.filled_since(since).unwrap(), 1);
    // Their rows stay, so no later gap takes an id a recheck or a session still holds.
    drop(a);
    let closed: Vec<i64> = rusqlite::Connection::open(&path)
        .unwrap()
        .prepare("SELECT id FROM gaps WHERE filled_at = '' ORDER BY id")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(closed, vec![3, 4]);
}

/// The migration runs under the store's write lock, which every search waits on: a step that
/// reads the whole table again for each open gap takes minutes on a store with thousands.
#[test]
fn closing_repeats_reads_the_gaps_once_not_once_for_each() {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    db.execute_batch(include_str!("../../migrations/activity/0001_activity.sql"))
        .unwrap();
    for step in include_str!("../../migrations/activity/0004_one_gap_a_question.sql").split(";\n") {
        if step.trim().is_empty() {
            continue;
        }
        let plan: Vec<String> = db
            .prepare(&format!("EXPLAIN QUERY PLAN {step}"))
            .unwrap()
            .query_map([], |r| r.get(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(!plan.iter().any(|l| l.contains("CORRELATED")), "{plan:?}");
        db.execute_batch(step).unwrap();
    }
}

fn reported<'a>(query: &'a str, shown: Option<&'a str>) -> Reported<'a> {
    Reported {
        kind: "missing",
        query,
        expected: "the step it already has",
        truth: "it shipped",
        source: "notes/step.md",
        shown,
    }
}

#[test]
fn a_reported_miss_is_kept_and_listed_newest_first() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("activity.db");
    let a = Activity::open(&path).unwrap();
    let first: jiff::Timestamp = "2026-12-07T01:00:00Z".parse().unwrap();
    let later: jiff::Timestamp = "2026-12-07T02:00:00Z".parse().unwrap();
    let one = a
        .report_miss(first, Door::Cli, &reported("older", None))
        .unwrap();
    let two = a
        .report_miss(later, Door::ClaudeCode, &reported("newer", Some("old.md")))
        .unwrap();
    drop(a);
    let a = Activity::open(&path).unwrap();
    let misses = a.misses().unwrap();
    assert_eq!(misses.len(), 2);
    let (newer, older) = (&misses[0], &misses[1]);
    assert_eq!((newer.id, older.id), (two, one));
    assert_eq!(newer.at, later);
    assert_eq!(newer.door, Door::ClaudeCode);
    assert_eq!(newer.query, "newer");
    assert_eq!(newer.shown.as_deref(), Some("old.md"));
    assert_eq!(older.at, first);
    assert_eq!(older.kind, "missing");
    assert_eq!(older.expected, "the step it already has");
    assert_eq!(older.truth, "it shipped");
    assert_eq!(older.source, "notes/step.md");
    assert_eq!(older.shown, None);
}

#[test]
fn an_activity_store_from_before_misses_gains_the_table() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("activity.db");
    let day = date(2026, 12, 6);
    {
        let old = rusqlite::Connection::open(&path).unwrap();
        old.execute_batch(include_str!("../../migrations/activity/0001_activity.sql"))
            .unwrap();
        old.execute_batch(include_str!("../../migrations/activity/0002_sends.sql"))
            .unwrap();
        old.execute_batch(
            "INSERT INTO meta(key, value) VALUES ('schema_version', '2');
             INSERT INTO counts(day, kind, door, n) VALUES ('2026-12-06', 'question', 'cli', 3);",
        )
        .unwrap();
    }
    let a = Activity::open(&path).unwrap();
    assert_eq!(
        a.day(day).unwrap(),
        vec![(Event::Question, Some(Door::Cli), 3)]
    );
    let at: jiff::Timestamp = "2026-12-07T01:00:00Z".parse().unwrap();
    a.report_miss(at, Door::Cli, &reported("kept", None))
        .unwrap();
    assert_eq!(a.misses().unwrap()[0].query, "kept");
}

#[test]
fn each_store_names_itself_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("activity.db");
    let named = Activity::open(&path).unwrap().store_id().unwrap();
    assert_eq!(Activity::open(&path).unwrap().store_id().unwrap(), named);
    let (_other, b) = store();
    assert_ne!(b.store_id().unwrap(), named);
}

fn slip<'a>(ask: &'a str, kind: &'a str) -> NewSlip<'a> {
    NewSlip {
        source: "daemon",
        kind,
        ask,
        room: "lane-bo",
        asker: "bo [c4e2a9]",
        owes: "ana",
        asked_at: "2026-12-06T05:14:59Z".parse().unwrap(),
        title: "For ana: a job",
        rel: "rooms/lane-bo/x.md",
        what: None,
    }
}

#[test]
fn slips_are_recorded_once() {
    let (_d, a) = store();
    let at: Timestamp = "2026-12-06T07:30:00Z".parse().unwrap();
    let first = a.record_slip(at, &slip("ask-1", "unshown")).unwrap();
    assert!(first.is_some());
    assert_eq!(a.record_slip(at, &slip("ask-1", "unshown")).unwrap(), None);
    assert!(
        a.record_slip(at, &slip("ask-1", "reported"))
            .unwrap()
            .is_some()
    );
    let all = a.slips().unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].owes, "ana");
    let unposted = a.unposted_slips().unwrap();
    assert_eq!(unposted.len(), 1, "only unshown slips are posted");
    a.mark_slip_posted(unposted[0].id, at).unwrap();
    assert!(a.unposted_slips().unwrap().is_empty());
}

#[test]
fn slips_since_is_set_once() {
    let (_d, a) = store();
    let first: Timestamp = "2026-12-06T05:00:00Z".parse().unwrap();
    assert_eq!(a.slips_since(first).unwrap(), first);
    let later: Timestamp = "2026-12-07T05:00:00Z".parse().unwrap();
    assert_eq!(a.slips_since(later).unwrap(), first);
}

mod stuck {
    use brain_index::activity::{Activity, NeedRow, NewCase, NewStuck, Tie, Top, WorkRow};
    use jiff::{SignedDuration, Timestamp};

    use super::store;

    fn t(hours: i64) -> Timestamp {
        "2026-12-01T00:00:00Z".parse::<Timestamp>().unwrap() + SignedDuration::from_hours(hours)
    }

    /// A store in memory takes and gives back what one on disk does, in every stuck table.
    #[test]
    fn an_in_memory_store_has_every_table() {
        let a = Activity::open_memory().unwrap();
        a.put_work(&work("pr:1", Some(t(3)))).unwrap();
        assert_eq!(a.work("pr:1").unwrap(), Some(work("pr:1", Some(t(3)))));
        a.tie(&Tie {
            key: "need:x".into(),
            other: "pr:1".into(),
            kind: "need".into(),
            name: "#1".into(),
            at: t(1),
        })
        .unwrap();
        assert_eq!(a.ties_of("pr:1").unwrap().len(), 1);
        a.add_wait(
            "SetToMove",
            "gh",
            "pr:1",
            "e1",
            SignedDuration::from_hours(2),
            t(2),
        )
        .unwrap();
        assert_eq!(
            a.waits("SetToMove", "gh", 5).unwrap(),
            [SignedDuration::from_hours(2)]
        );
        let n = NeedRow {
            key: "need:x".into(),
            status: "open".into(),
            closed_by: None,
            closed_at: None,
            said: Some(t(0)),
            review_start: t(24),
            text: "#1".into(),
        };
        a.put_need(&n).unwrap();
        assert_eq!(a.need("need:x").unwrap(), Some(n));
        assert!(a.open_stuck().unwrap().is_empty());
        assert_eq!(a.earliest_stuck_at().unwrap(), Some(t(3)));
    }

    fn work(key: &str, stuck_at: Option<Timestamp>) -> WorkRow {
        WorkRow {
            key: key.into(),
            source: "brain".into(),
            open: true,
            owner: None,
            next: "owner".into(),
            by: None,
            progress: None,
            why: None,
            no_ai: false,
            first_seen: t(0),
            last_event: None,
            last_event_at: None,
            anchor: key.into(),
            stuck_at,
            moves: Vec::new(),
            names: Vec::new(),
        }
    }

    fn stall(anchor: &str) -> NewStuck {
        NewStuck {
            at: t(5),
            anchor: anchor.into(),
            reason: "OwnerStopped".into(),
            holds: vec![("OwnerStopped".into(), anchor.into(), t(3))],
            raised_to: "owner".into(),
            action: "restart it".into(),
            limit: SignedDuration::from_hours(2),
            waited: SignedDuration::from_hours(3),
        }
    }

    #[test]
    fn a_work_row_reads_back_as_written() {
        let (_d, a) = store();
        let mut w = work("pr:1", Some(t(3)));
        w.owner = Some("session:a".into());
        w.by = Some(t(9));
        w.why = Some("conflicts".into());
        w.moves = vec![("Progress".into(), t(1)), ("Read".into(), t(2))];
        w.names = vec!["#1".into(), "pr one".into()];
        a.put_work(&w).unwrap();
        assert_eq!(a.work("pr:1").unwrap(), Some(w.clone()));
        w.moves = vec![("Close".into(), t(4))];
        w.names = vec![];
        a.put_work(&w).unwrap();
        assert_eq!(a.work("pr:1").unwrap(), Some(w));
        assert_eq!(a.work("pr:2").unwrap(), None);
    }

    #[test]
    fn a_second_raise_of_one_anchor_is_none() {
        let (_d, a) = store();
        let id = a.raise(&stall("x")).unwrap();
        assert!(id.is_some());
        assert_eq!(a.raise(&stall("x")).unwrap(), None);
        assert!(a.raise(&stall("y")).unwrap().is_some());
        let open = a.open_stuck().unwrap();
        assert_eq!(open.len(), 2);
        assert_eq!(
            open[0].holds,
            vec![("OwnerStopped".to_string(), "x".to_string(), t(3))]
        );
        assert_eq!(open[0].limit, SignedDuration::from_hours(2));
    }

    #[test]
    fn a_cleared_stall_can_be_raised_again() {
        let (_d, a) = store();
        let id = a.raise(&stall("x")).unwrap().unwrap();
        a.clear_stuck(id, t(6), "post 1").unwrap();
        assert!(a.open_stuck().unwrap().is_empty());
        assert!(a.raise(&stall("x")).unwrap().is_some());
    }

    #[test]
    fn earliest_stuck_at_skips_closed_and_unset() {
        let (_d, a) = store();
        assert_eq!(a.earliest_stuck_at().unwrap(), None);
        let mut closed = work("a", Some(t(1)));
        closed.open = false;
        a.put_work(&closed).unwrap();
        a.put_work(&work("b", None)).unwrap();
        a.put_work(&work("c", Some(t(7)))).unwrap();
        a.put_work(&work("d", Some(t(4)))).unwrap();
        assert_eq!(a.earliest_stuck_at().unwrap(), Some(t(4)));
        a.close_work("d", t(5), "post 9").unwrap();
        assert_eq!(a.earliest_stuck_at().unwrap(), Some(t(7)));
        let d = a.work("d").unwrap().unwrap();
        assert!(!d.open);
        assert_eq!(d.last_event.as_deref(), Some("post 9"));
    }

    #[test]
    fn ties_of_reads_both_directions() {
        let (_d, a) = store();
        let tie = |key: &str, other: &str, kind: &str| Tie {
            key: key.into(),
            other: other.into(),
            kind: kind.into(),
            name: String::new(),
            at: t(1),
        };
        a.tie(&tie("b", "a", "replaces")).unwrap();
        a.tie(&tie("need:n", "b", "need")).unwrap();
        a.tie(&tie("c", "d", "replaces")).unwrap();
        let mut of_b = a.ties_of("b").unwrap();
        of_b.sort_by(|x, y| x.key.cmp(&y.key));
        assert_eq!(
            of_b,
            vec![tie("b", "a", "replaces"), tie("need:n", "b", "need")]
        );
    }

    #[test]
    fn untie_removes_only_its_kind() {
        let (_d, a) = store();
        let tie = |other: &str, kind: &str, name: &str| Tie {
            key: "k".into(),
            other: other.into(),
            kind: kind.into(),
            name: name.into(),
            at: t(1),
        };
        a.tie(&tie("a", "replaces", "")).unwrap();
        a.tie(&tie("b", "need", "#b")).unwrap();
        a.tie(&tie("c", "need", "#c")).unwrap();
        a.untie("k", "need").unwrap();
        assert_eq!(a.ties_of("k").unwrap(), vec![tie("a", "replaces", "")]);
    }

    #[test]
    fn open_names_lists_only_open_items() {
        let (_d, a) = store();
        let mut open = work("a", None);
        open.names = vec!["#1".into()];
        let mut closed = work("b", None);
        closed.names = vec!["#2".into()];
        closed.open = false;
        a.put_work(&open).unwrap();
        a.put_work(&closed).unwrap();
        assert_eq!(
            a.open_names().unwrap(),
            vec![("#1".to_string(), "a".to_string())]
        );
    }

    #[test]
    fn waits_come_newest_first() {
        let (_d, a) = store();
        for (i, h) in [3, 1, 2].into_iter().enumerate() {
            let held = a
                .add_wait(
                    "SetToMove",
                    "gh",
                    &format!("i{i}"),
                    "e",
                    SignedDuration::from_hours(h),
                    t(i as i64),
                )
                .unwrap();
            assert!(held);
        }
        let h = SignedDuration::from_hours;
        assert_eq!(
            a.waits("SetToMove", "gh", 10).unwrap(),
            vec![h(2), h(1), h(3)]
        );
        assert_eq!(a.waits("SetToMove", "gh", 2).unwrap(), vec![h(2), h(1)]);
    }

    #[test]
    fn the_same_event_twice_records_one_wait() {
        let (_d, a) = store();
        let h = SignedDuration::from_hours;
        assert!(
            a.add_wait("SetToMove", "gh", "i", "post 1", h(1), t(1))
                .unwrap()
        );
        assert!(
            !a.add_wait("SetToMove", "gh", "i", "post 1", h(5), t(2))
                .unwrap()
        );
        assert!(
            a.add_wait("SetToMove", "gh", "i", "post 2", h(5), t(2))
                .unwrap()
        );
        assert_eq!(a.waits("SetToMove", "gh", 10).unwrap(), vec![h(5), h(1)]);
    }

    #[test]
    fn waits_are_kept_per_source() {
        let (_d, a) = store();
        let h = SignedDuration::from_hours;
        a.add_wait("SetToMove", "gh", "i", "e", h(1), t(1)).unwrap();
        a.add_wait("SetToMove", "brain", "j", "e", h(2), t(1))
            .unwrap();
        a.add_wait("Replaced", "gh", "k", "e", h(3), t(1)).unwrap();
        assert_eq!(a.waits("SetToMove", "gh", 10).unwrap(), vec![h(1)]);
    }

    #[test]
    fn a_failed_transaction_writes_nothing() {
        let (_d, a) = store();
        let r: anyhow::Result<()> = a.transaction(|a| {
            a.put_work(&work("a", Some(t(1))))?;
            anyhow::bail!("no")
        });
        assert!(r.is_err());
        assert_eq!(a.work("a").unwrap(), None);
        a.transaction(|a| a.put_work(&work("a", Some(t(1)))))
            .unwrap();
        assert!(a.work("a").unwrap().is_some());
    }

    #[test]
    fn a_need_reads_back_and_is_found_by_a_name_in_its_text() {
        let (_d, a) = store();
        let n = NeedRow {
            key: "need:gst".into(),
            status: "open".into(),
            closed_by: None,
            closed_at: None,
            said: Some(t(0)),
            review_start: t(24),
            text: "GST: merge PR #1198".into(),
        };
        a.put_need(&n).unwrap();
        assert_eq!(a.need("need:gst").unwrap(), Some(n.clone()));
        assert_eq!(a.needs_naming("pr #1198").unwrap(), vec![n.clone()]);
        assert_eq!(a.needs_naming("#77").unwrap(), vec![]);
        let mut muller = n.clone();
        muller.key = "need:muller".into();
        muller.text = "Müller quote".into();
        a.put_need(&muller).unwrap();
        assert_eq!(
            a.needs_naming("MÜLLER QUOTE").unwrap(),
            vec![muller.clone()]
        );
        a.drop_need("need:muller").unwrap();
        let mut done = n.clone();
        done.status = "done".into();
        a.put_need(&done).unwrap();
        assert_eq!(a.needs_naming("#1198").unwrap(), vec![]);
        done.closed_at = Some(t(24));
        a.put_need(&done).unwrap();
        assert_eq!(a.needs_naming("#1198").unwrap(), vec![done.clone()]);
        a.drop_need("need:gst").unwrap();
        assert_eq!(a.need("need:gst").unwrap(), None);
    }

    #[test]
    fn posts_taken_at_never_moves_back() {
        let (_d, a) = store();
        assert_eq!(a.posts_taken_at().unwrap(), None);
        a.take_posts_until(t(8)).unwrap();
        a.take_posts_until(t(3)).unwrap();
        assert_eq!(a.posts_taken_at().unwrap(), Some(t(8)));
        let mut w = work("a", None);
        w.last_event_at = Some(t(9));
        a.put_work(&w).unwrap();
        assert_eq!(a.posts_taken_at().unwrap(), Some(t(8)));
    }

    /// The mark keeps every id from its own second, which the start scan reads again.
    #[test]
    fn a_post_is_taken_once_until_the_mark_passes_its_second() {
        let (_d, a) = store();
        let ms = |n: i64| SignedDuration::from_millis(n);
        assert!(a.take_post("p1", t(3)).unwrap());
        assert!(a.take_post("p2", t(3) + ms(400)).unwrap());
        assert!(!a.take_post("p1", t(3)).unwrap());
        a.take_posts_until(t(3) + ms(900)).unwrap();
        assert!(!a.take_post("p1", t(3)).unwrap());
        assert!(!a.take_post("p2", t(3) + ms(400)).unwrap());
        a.take_posts_until(t(3) + ms(1000)).unwrap();
        assert!(a.take_post("p1", t(3)).unwrap());
    }

    #[test]
    fn owned_by_lists_only_open_items_of_that_owner() {
        let (_d, a) = store();
        for (key, owner, open) in [
            ("a", "session:x", true),
            ("b", "session:x", false),
            ("c", "session:y", true),
        ] {
            let mut w = work(key, None);
            w.owner = Some(owner.into());
            w.open = open;
            a.put_work(&w).unwrap();
        }
        let keys: Vec<String> = a
            .owned_by("session:x")
            .unwrap()
            .into_iter()
            .map(|w| w.key)
            .collect();
        assert_eq!(keys, ["a"]);
    }

    #[test]
    fn a_piece_is_every_row_of_its_anchor() {
        let (_d, a) = store();
        let mut b = work("b", None);
        b.anchor = "a".into();
        a.put_work(&work("a", None)).unwrap();
        a.put_work(&b).unwrap();
        a.put_work(&work("c", None)).unwrap();
        let keys: Vec<String> = a.piece("a").unwrap().into_iter().map(|w| w.key).collect();
        assert_eq!(keys, ["a", "b"]);
    }

    /// A stall is said on a turn once: the mark changes only a row not yet said, and says which.
    #[test]
    fn mark_stuck_shown_changes_only_unshown_rows() {
        let (_d, a) = store();
        let one = a.raise(&stall("x")).unwrap().unwrap();
        let two = a.raise(&stall("y")).unwrap().unwrap();
        assert_eq!(a.mark_stuck_shown(&[one], t(5)).unwrap(), vec![one]);
        assert_eq!(a.mark_stuck_shown(&[one, two], t(6)).unwrap(), vec![two]);
        assert!(a.mark_stuck_shown(&[one, two], t(7)).unwrap().is_empty());
        let shown: Vec<_> = a.open_stuck().unwrap().iter().map(|s| s.shown).collect();
        assert_eq!(shown, vec![Some(t(5)), Some(t(6))]);
    }

    /// A cleared stall is never said.
    #[test]
    fn a_cleared_stall_is_not_marked_shown() {
        let (_d, a) = store();
        let id = a.raise(&stall("x")).unwrap().unwrap();
        a.clear_stuck(id, t(2), "moved").unwrap();
        assert!(a.mark_stuck_shown(&[id], t(3)).unwrap().is_empty());
    }

    #[test]
    fn a_stall_keeps_its_holds_posting_and_post() {
        let (_d, a) = store();
        let id = a.raise(&stall("x")).unwrap().unwrap();
        let holds = vec![
            ("AskWent".to_string(), "y".to_string(), t(4)),
            ("OwnerStopped".into(), "x".into(), t(3)),
        ];
        let top = Top {
            reason: "AskWent".into(),
            raised_to: "person".into(),
            action: "ask again or close it".into(),
            limit: SignedDuration::ZERO,
        };
        a.set_holds(id, &top, &holds).unwrap();
        a.mark_stuck_posting(id, Some("squads")).unwrap();
        a.mark_stuck_posted(id, t(7)).unwrap();
        // A second mark, as a crash check may make, keeps the first post time.
        a.mark_stuck_posted(id, t(9)).unwrap();
        let s = &a.open_stuck().unwrap()[0];
        assert_eq!((s.reason.as_str(), &s.holds), ("AskWent", &holds));
        assert_eq!(
            (s.raised_to.as_str(), s.action.as_str(), s.limit),
            ("person", "ask again or close it", SignedDuration::ZERO)
        );
        assert_eq!(
            (s.posting.as_deref(), s.posted),
            (Some("squads"), Some(t(7)))
        );
        a.rekey_stuck("x", "y").unwrap();
        assert_eq!(a.open_stuck().unwrap()[0].anchor, "y");
    }

    #[test]
    fn a_case_is_kept_as_given() {
        let (_d, a) = store();
        let c = NewCase {
            at: t(1),
            from: "chat".into(),
            kind: "missed".into(),
            anchor: "a".into(),
            keys: "[\"a\"]".into(),
            events: "[]".into(),
            expected: "raised by t2".into(),
        };
        let id = a.add_case(&c).unwrap();
        assert_eq!(a.case(id).unwrap(), Some(c));
    }

    /// The activity migrations of the last release, 0.8.0.
    const RELEASED: &[&str] = &[
        include_str!("../../migrations/activity/0001_activity.sql"),
        include_str!("../../migrations/activity/0002_sends.sql"),
        include_str!("../../migrations/activity/0003_misses.sql"),
        include_str!("../../migrations/activity/0004_one_gap_a_question.sql"),
        include_str!("../../migrations/activity/0005_slips.sql"),
    ];

    #[test]
    fn activity_from_a_newer_brain_is_refused_as_newer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("activity.db");
        Activity::open(&path).unwrap();
        let Err(err) = brain_index::db::open(&path, RELEASED, brain_index::db::Durability::Normal)
        else {
            panic!("refused");
        };
        assert!(
            err.downcast_ref::<brain_index::db::Newer>().is_some(),
            "{err:#}"
        );
    }

    #[test]
    fn open_current_reads_a_migrated_store_and_refuses_a_missing_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("activity.db");
        let busy = std::time::Duration::from_millis(100);
        let err = Activity::open_current(&path, busy).err().expect("missing");
        assert!(err.downcast_ref::<brain_index::store::Updating>().is_some());
        assert!(!path.exists());
        // A store the last release made is not migrated by a reader.
        let old = dir.path().join("old.db");
        drop(brain_index::db::open(&old, RELEASED, brain_index::db::Durability::Normal).unwrap());
        let Err(err) = Activity::open_current(&old, busy) else {
            panic!("behind");
        };
        assert!(err.downcast_ref::<brain_index::store::Updating>().is_some());
        assert!(Activity::open_current(&old, busy).is_err());
        Activity::open(&path)
            .unwrap()
            .put_work(&work("a", Some(t(1))))
            .unwrap();
        let a = Activity::open_current(&path, busy).unwrap();
        assert_eq!(a.earliest_stuck_at().unwrap(), Some(t(1)));
    }
}
