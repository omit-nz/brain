use brain_index::Asker;
use brain_index::activity::{
    Activity, BRAIN_ACTIVITY_MIGRATIONS, LEGACY_ACTIVITY_MIGRATIONS, NewSlip, Reported, readable,
};
use brain_index::db::{self, Durability};
use brain_index::files;
use brain_note::floor::{Caller, Tier};
use brain_report::{Door, Event};
use jiff::Timestamp;
use jiff::civil::date;

/// A data folder a writer has made, activity namespace and all.
fn made() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    crate::make(dir.path());
    let brain = dir.path().join(files::BRAIN);
    drop(db::open(&brain, BRAIN_ACTIVITY_MIGRATIONS, Durability::Full).unwrap());
    dir
}

fn store() -> (tempfile::TempDir, Activity) {
    let dir = made();
    let a = Activity::open(dir.path()).unwrap();
    (dir, a)
}

#[test]
fn a_reader_before_brain_made_creates_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let Err(e) = Activity::open(dir.path()) else {
        panic!("opened a folder no writer made");
    };
    assert!(e.is::<brain_index::store::Updating>(), "{e:#}");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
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
        let mode = std::fs::metadata(dir.path().join(files::BRAIN))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0, "{mode:o}");
    }
    #[cfg(windows)]
    assert!(dir.path().join(files::BRAIN).is_file());
}

#[test]
fn a_gap_is_logged_and_filled_once() {
    let (_dir, a) = store();
    let t1: jiff::Timestamp = "2026-11-25T01:00:00Z".parse().unwrap();
    let t2: jiff::Timestamp = "2026-11-25T02:00:00Z".parse().unwrap();
    a.log_gap(
        t1,
        Door::Cli,
        "who signs the lease",
        Some("clients"),
        &Asker::Person,
    )
    .unwrap();
    a.log_gap(
        t2,
        Door::ClaudeCode,
        "what is the wifi password",
        None,
        &Asker::Person,
    )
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
    assert_eq!(a.filled_since(t1, &Asker::Person).unwrap(), 1);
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
    let (_dir, a) = store();
    let at: jiff::Timestamp = "2026-12-05T01:00:00Z".parse().unwrap();
    let day: jiff::civil::Date = "2026-12-05".parse().unwrap();
    let door = brain_report::Door::Cli;
    let logged = |a: &Activity, query| {
        let (id, _) = a.log_gap(at, door, query, None, &Asker::Person).unwrap();
        a.count(day, brain_report::Event::GapLogged, Some(door))
            .unwrap();
        id
    };
    let first = logged(&a, "first");
    a.withdraw_gap(first, day, door).unwrap();
    assert!(a.open_gaps(10).unwrap().is_empty());
    assert!(a.day(day).unwrap().is_empty());
    assert_eq!(
        a.filled_since(jiff::Timestamp::UNIX_EPOCH, &Asker::Person)
            .unwrap(),
        0
    );
    let second = logged(&a, "second");
    assert_ne!(first, second);
    // A recheck that read the first before it was taken back fills nothing.
    assert!(!a.fill_gap(first, at).unwrap());
    // A filled gap was a miss: it and its count stay.
    assert!(a.fill_gap(second, at).unwrap());
    a.withdraw_gap(second, day, door).unwrap();
    assert_eq!(
        a.filled_since(jiff::Timestamp::UNIX_EPOCH, &Asker::Person)
            .unwrap(),
        1
    );
    assert_eq!(a.day(day).unwrap().len(), 1);
}

#[test]
fn a_question_has_one_open_gap_whichever_door_asks() {
    let (_dir, a) = store();
    let at: jiff::Timestamp = "2026-12-07T01:00:00Z".parse().unwrap();
    let first = a
        .log_gap(at, Door::Cli, "who signs the lease", None, &Asker::Person)
        .unwrap();
    assert!(first.1);
    let again = a
        .log_gap(
            at,
            Door::ClaudeCode,
            " Who signs the lease ",
            None,
            &Asker::Person,
        )
        .unwrap();
    assert_eq!(again, (first.0, false));
    assert_eq!(a.open_gaps(10).unwrap().len(), 1);
    // Asked again later, it is the newest gap once more, under the id it had: a recheck reads the
    // newest gaps only, and a question still being asked must stay among them.
    let later: jiff::Timestamp = "2026-12-07T02:00:00Z".parse().unwrap();
    let latest: jiff::Timestamp = "2026-12-07T03:00:00Z".parse().unwrap();
    a.log_gap(
        later,
        Door::Cli,
        "what is the wifi password",
        None,
        &Asker::Person,
    )
    .unwrap();
    a.log_gap(
        latest,
        Door::ClaudeCode,
        "WHO SIGNS THE LEASE",
        None,
        &Asker::Person,
    )
    .unwrap();
    let newest = a.open_gaps(1).unwrap().remove(0);
    assert_eq!((newest.id, newest.at), (first.0, latest));
    assert_eq!(newest.query, "who signs the lease");
    // A door whose clock is behind never moves it back.
    a.log_gap(at, Door::Cli, "who signs the lease", None, &Asker::Person)
        .unwrap();
    assert_eq!(a.open_gaps(1).unwrap()[0].at, latest);
    // Once it is filled, the same question unanswered is a new gap.
    assert!(a.fill_gap(first.0, at).unwrap());
    let after = a
        .log_gap(at, Door::Cli, "who signs the lease", None, &Asker::Person)
        .unwrap();
    assert!(after.1 && after.0 != first.0);
}

/// Another process may fill or take back the gap at any moment: a repeat still finds it open or
/// logs it anew, never neither.
#[test]
fn a_gap_closed_while_it_is_asked_again_is_open_or_new() {
    let (dir, a) = store();
    let at: jiff::Timestamp = "2026-12-07T01:00:00Z".parse().unwrap();
    let data = dir.path().to_path_buf();
    let closer = std::thread::spawn(move || {
        let b = Activity::open(&data).unwrap();
        for _ in 0..300 {
            for gap in b.open_gaps(1).unwrap() {
                b.fill_gap(gap.id, at).unwrap();
            }
        }
    });
    for _ in 0..300 {
        a.log_gap(at, Door::Cli, "who signs the lease", None, &Asker::Person)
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
    let new = db::open(&path, LEGACY_ACTIVITY_MIGRATIONS, Durability::Normal).unwrap();
    let ids = |sql: &str| -> Vec<i64> {
        new.prepare(sql)
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    let open = "SELECT id FROM gaps WHERE filled_at IS NULL ORDER BY at DESC, id DESC";
    assert_eq!(ids(open), vec![2, 5]);
    // The one kept was last asked when its latest repeat was.
    let at: String = new
        .query_row("SELECT at FROM gaps WHERE id = 2", [], |r| r.get(0))
        .unwrap();
    assert_eq!(at, "2026-12-07T01:00:00Z");
    // The gaps closed as repeats were never filled, and the one that was keeps its time.
    let filled = "SELECT id FROM gaps WHERE filled_at >= '2026-12-01T00:00:00Z'";
    assert_eq!(ids(filled), vec![1]);
    // Their rows stay, so no later gap takes an id a recheck or a session still holds.
    let closed = "SELECT id FROM gaps WHERE filled_at = '' ORDER BY id";
    assert_eq!(ids(closed), vec![3, 4]);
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
    let dir = made();
    let a = Activity::open(dir.path()).unwrap();
    let first: jiff::Timestamp = "2026-12-07T01:00:00Z".parse().unwrap();
    let later: jiff::Timestamp = "2026-12-07T02:00:00Z".parse().unwrap();
    let one = a
        .report_miss(first, Door::Cli, &reported("older", None), &Asker::Person)
        .unwrap();
    let two = a
        .report_miss(
            later,
            Door::ClaudeCode,
            &reported("newer", Some("old.md")),
            &Asker::Person,
        )
        .unwrap();
    drop(a);
    let a = Activity::open(dir.path()).unwrap();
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
    let new = db::open(&path, LEGACY_ACTIVITY_MIGRATIONS, Durability::Normal).unwrap();
    let n: i64 = new
        .query_row(
            "SELECT n FROM counts WHERE day = ?1 AND kind = 'question' AND door = 'cli'",
            [day.to_string()],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 3);
    new.execute_batch(
        "INSERT INTO misses(at, door, kind, query, expected, truth, source)
         VALUES ('2026-12-07T01:00:00Z', 'cli', 'missing', 'kept', 'e', 't', 's')",
    )
    .unwrap();
}

#[test]
fn each_store_names_itself_once() {
    let dir = made();
    let named = Activity::open(dir.path()).unwrap().store_id().unwrap();
    assert_eq!(
        Activity::open(dir.path()).unwrap().store_id().unwrap(),
        named
    );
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
        by: &Asker::Unknown,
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

/// A session's report is one for each that makes it, and reads back as what it is; what the daemon
/// raises is one for all.
#[test]
fn a_reported_slip_is_kept_once_for_each_that_reports_it() {
    let (_d, a) = store();
    let at: Timestamp = "2026-12-07T01:00:00Z".parse().unwrap();
    let askers = [
        Asker::Person,
        Asker::Unknown,
        tool(Tier::Consumer, "anthropic", None),
        tool(Tier::Commercial, "anthropic", Some("sam")),
    ];
    for by in &askers {
        let reported = NewSlip {
            by,
            ..slip("a", "reported")
        };
        assert!(a.record_slip(at, &reported).unwrap().is_some(), "{by:?}");
        assert_eq!(a.record_slip(at, &reported).unwrap(), None, "{by:?}");
    }
    assert!(a.record_slip(at, &slip("a", "unshown")).unwrap().is_some());
    assert_eq!(a.record_slip(at, &slip("a", "unshown")).unwrap(), None);
    let kinds: Vec<String> = a.slips().unwrap().into_iter().map(|s| s.kind).collect();
    let reported = kinds.iter().filter(|k| *k == "reported").count();
    assert_eq!((reported, kinds.len()), (askers.len(), askers.len() + 1));
}

#[test]
fn slips_since_is_set_once() {
    let (_d, a) = store();
    let first: Timestamp = "2026-12-06T05:00:00Z".parse().unwrap();
    assert_eq!(a.slips_since(first).unwrap(), first);
    let later: Timestamp = "2026-12-07T05:00:00Z".parse().unwrap();
    assert_eq!(a.slips_since(later).unwrap(), first);
}

fn tool(tier: Tier, provider: &str, person: Option<&str>) -> Asker {
    Asker::Tool(Caller {
        tier,
        provider: provider.into(),
        person: person.map(Into::into),
    })
}

#[test]
fn a_row_remembers_who_wrote_it() {
    let (_d, a) = store();
    let at: Timestamp = "2026-12-07T01:00:00Z".parse().unwrap();
    let ana = tool(Tier::Commercial, "anthropic", Some("ana"));
    let askers = [
        Asker::Person,
        Asker::Unknown,
        ana,
        tool(Tier::Owner, "openai", None),
    ];
    for (i, by) in askers.iter().enumerate() {
        a.log_gap(at, Door::Cli, &format!("question {i}"), None, by)
            .unwrap();
        a.report_miss(at, Door::Cli, &reported(&format!("miss {i}"), None), by)
            .unwrap();
        let ask = format!("ask-{i}");
        let mut s = slip(&ask, "reported");
        s.by = by;
        a.record_slip(at, &s).unwrap();
    }
    let (gaps, misses, slips) = (
        a.open_gaps(10).unwrap(),
        a.misses().unwrap(),
        a.slips().unwrap(),
    );
    for (i, by) in askers.iter().enumerate() {
        let by = Some(by.clone());
        let gap = gaps.iter().find(|g| g.query == format!("question {i}"));
        assert_eq!(gap.unwrap().by, by);
        let miss = misses.iter().find(|m| m.query == format!("miss {i}"));
        assert_eq!(miss.unwrap().by, by);
        let slip = slips.iter().find(|s| s.ask == format!("ask-{i}"));
        assert_eq!(slip.unwrap().by, by);
    }
}

#[test]
fn a_row_is_read_by_the_person_and_by_an_asker_no_stricter_than_the_row() {
    let consumer = tool(Tier::Consumer, "anthropic", None);
    let commercial = tool(Tier::Commercial, "anthropic", None);
    let owner = tool(Tier::Owner, "anthropic", None);
    // The person reads everything, a row from before askers were recorded included.
    assert!(readable(None, &Asker::Person));
    assert!(readable(Some(&commercial), &Asker::Person));
    // No one else reads that row.
    for reader in [&Asker::Unknown, &consumer, &commercial, &owner] {
        assert!(!readable(None, reader));
    }
    // The person meets every floor, so no tool of any tier reads their row.
    assert!(!readable(Some(&Asker::Person), &commercial));
    assert!(!readable(Some(&Asker::Person), &owner));
    // Of one provider, by tier, an unknown caller below them all.
    assert!(readable(Some(&Asker::Unknown), &Asker::Unknown));
    assert!(readable(Some(&Asker::Unknown), &consumer));
    assert!(!readable(Some(&consumer), &Asker::Unknown));
    assert!(readable(Some(&consumer), &commercial));
    assert!(!readable(Some(&commercial), &consumer));
    assert!(readable(Some(&commercial), &commercial));
}

/// A floor names providers and people too, so a row is read only by one that meets every floor
/// the asker of the row meets.
#[test]
fn a_row_is_read_by_no_other_provider_and_by_no_other_person_than_its_askers() {
    let row = tool(Tier::Commercial, "anthropic", Some("riley"));
    let cases = [
        (tool(Tier::Commercial, "anthropic", Some("riley")), true),
        (tool(Tier::Owner, "anthropic", Some("riley")), true),
        (tool(Tier::Consumer, "anthropic", Some("riley")), false),
        (tool(Tier::Commercial, "google", Some("riley")), false),
        (tool(Tier::Owner, "google", Some("riley")), false),
        (tool(Tier::Commercial, "anthropic", Some("sam")), false),
        (tool(Tier::Commercial, "anthropic", None), false),
    ];
    for (reader, read) in cases {
        assert_eq!(readable(Some(&row), &reader), read, "{reader:?}");
    }
    // A row whose asker named no person is under no list of people.
    let anyone = tool(Tier::Commercial, "anthropic", None);
    let named = tool(Tier::Commercial, "anthropic", Some("sam"));
    assert!(readable(Some(&anyone), &named));
}

#[test]
fn a_row_from_before_askers_were_recorded_has_none() {
    let dir = made();
    let c = rusqlite::Connection::open(dir.path().join(files::BRAIN)).unwrap();
    c.execute(
        "INSERT INTO gaps(at, door, query) VALUES ('2026-12-01T00:00:00Z', 'cli', 'an old question')",
        [],
    )
    .unwrap();
    drop(c);
    let a = Activity::open(dir.path()).unwrap();
    let old = a.open_gaps(10).unwrap();
    assert_eq!(old.len(), 1);
    assert_eq!(old[0].by, None);
}

#[test]
fn a_question_has_one_open_gap_for_each_that_asked_it() {
    let (_d, a) = store();
    let at: Timestamp = "2026-12-07T01:00:00Z".parse().unwrap();
    let askers = [
        Asker::Unknown,
        Asker::Person,
        tool(Tier::Consumer, "anthropic", None),
        tool(Tier::Commercial, "anthropic", None),
        tool(Tier::Commercial, "openai", None),
        tool(Tier::Commercial, "openai", Some("sam")),
    ];
    let log = |query: &str, by: &Asker| a.log_gap(at, Door::Cli, query, None, by).unwrap();
    let first: Vec<(i64, bool)> = askers.iter().map(|by| log("who signs", by)).collect();
    assert!(first.iter().all(|(_, new)| *new), "{first:?}");
    // Each asked again, in other spacing and case, is the gap of the one that asks.
    let again: Vec<(i64, bool)> = askers.iter().map(|by| log(" Who Signs ", by)).collect();
    let same: Vec<(i64, bool)> = first.iter().map(|(id, _)| (*id, false)).collect();
    assert_eq!(again, same);
    assert_eq!(a.open_gaps(10).unwrap().len(), askers.len());
}

/// A store the step before made takes the asker into the key of an open gap: each row keeps the
/// asker it had, and one with none is still the person's.
#[test]
fn an_open_gap_from_before_gaps_were_kept_for_each_asker_keeps_its_own() {
    let dir = tempfile::tempdir().unwrap();
    crate::make(dir.path());
    let brain = dir.path().join(files::BRAIN);
    let before = BRAIN_ACTIVITY_MIGRATIONS.first(2);
    let old = db::open(&brain, &before, Durability::Full).unwrap();
    old.execute_batch(
        "INSERT INTO gaps(id, at, door, query, by_tier) VALUES
            (1, '2026-12-01T00:00:00Z', 'cli', 'an old question', NULL),
            (2, '2026-12-02T00:00:00Z', 'cli', 'a later question', 'unknown');",
    )
    .unwrap();
    drop(old);
    drop(db::open(&brain, BRAIN_ACTIVITY_MIGRATIONS, Durability::Full).unwrap());
    let a = Activity::open(dir.path()).unwrap();
    let kept: Vec<_> = a
        .open_gaps(10)
        .unwrap()
        .into_iter()
        .map(|g| (g.id, g.by))
        .collect();
    assert_eq!(kept, [(2, Some(Asker::Unknown)), (1, None)]);
    assert!(readable(kept[1].1.as_ref(), &Asker::Person));
    assert!(!readable(kept[1].1.as_ref(), &Asker::Unknown));

    let at: Timestamp = "2026-12-07T01:00:00Z".parse().unwrap();
    let log = |query: &str, by: &Asker| a.log_gap(at, Door::Cli, query, None, by).unwrap();
    assert_eq!(log("an old question", &Asker::Person), (1, false));
    assert_eq!(log("a later question", &Asker::Unknown), (2, false));
    assert_eq!(log("an old question", &Asker::Unknown), (3, true));
    assert_eq!(log("a later question", &Asker::Person), (4, true));
}

#[test]
fn filled_gaps_are_counted_of_what_the_reader_may_read() {
    let (_d, a) = store();
    let at: Timestamp = "2026-12-07T01:00:00Z".parse().unwrap();
    let consumer = tool(Tier::Consumer, "anthropic", None);
    let commercial = tool(Tier::Commercial, "anthropic", None);
    for (query, by) in [("one", &consumer), ("two", &commercial)] {
        let (id, _) = a.log_gap(at, Door::Cli, query, None, by).unwrap();
        a.fill_gap(id, at).unwrap();
    }
    let filled = |reader: &Asker| a.filled_since(at, reader).unwrap();
    assert_eq!(filled(&Asker::Person), 2);
    assert_eq!(filled(&commercial), 2);
    assert_eq!(filled(&consumer), 1);
    assert_eq!(filled(&Asker::Unknown), 0);
}
