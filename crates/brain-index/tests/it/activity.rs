use brain_index::activity::{
    Activity, BRAIN_ACTIVITY_MIGRATIONS, LEGACY_ACTIVITY_MIGRATIONS, NewSlip, Reported, SendState,
    SendState::*, SlipState,
};
use brain_index::db::{self, Durability};
use brain_index::files;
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
    let (_dir, a) = store();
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
        .report_miss(first, Door::Cli, &reported("older", None))
        .unwrap();
    let two = a
        .report_miss(later, Door::ClaudeCode, &reported("newer", Some("old.md")))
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
    a.mark_slip_posting(unposted[0].id, Some("room")).unwrap();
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

const SENT_ON: jiff::civil::Date = date(2026, 12, 19);
const ANY: [SendState; 4] = [Pending, Sent, Refused, Failed];

/// A store with `SENT_ON`'s report ledgered and each of `outcomes` recorded for it in turn.
fn ledgered(outcomes: &[(SendState, &str)]) -> (tempfile::TempDir, Activity) {
    let (dir, a) = store();
    let at: Timestamp = "2026-12-20T01:00:00Z".parse().unwrap();
    a.ledger(SENT_ON, at, b"{}", "sig").unwrap();
    for (state, detail) in outcomes {
        a.outcome(SENT_ON, *state, detail).unwrap();
    }
    (dir, a)
}

/// Holds `SENT_ON`, once `outcomes` are recorded, to `kept`: none of `later` changes its row.
fn stays(outcomes: &[(SendState, &str)], kept: (SendState, &str), later: &[SendState]) {
    let (_d, a) = ledgered(outcomes);
    let row = a.send(SENT_ON).unwrap();
    let stands = row.as_ref().map(|r| (r.state, r.outcome.as_str()));
    assert_eq!(stands, Some(kept));
    for to in later {
        assert!(a.outcome(SENT_ON, *to, "503").is_err(), "{to:?}");
        assert_eq!(a.send(SENT_ON).unwrap(), row, "{to:?}");
    }
}

#[test]
fn a_sent_day_cannot_become_failed() {
    stays(&[(Sent, "")], (Sent, "sent"), &ANY);
}

#[test]
fn a_refused_day_cannot_become_sent() {
    stays(&[(Refused, "400")], (Refused, "refused: 400"), &ANY);
}

#[test]
fn no_day_goes_back_to_pending() {
    stays(&[], (Pending, "pending"), &[Pending]);
    stays(&[(Failed, "503")], (Failed, "failed: 503"), &[Pending]);
}

#[test]
fn a_failed_day_may_be_sent_on_a_retry() {
    let (_d, a) = ledgered(&[(Failed, "503"), (Failed, "TimedOut"), (Sent, "")]);
    assert_eq!(a.send(SENT_ON).unwrap().unwrap().state, Sent);
    // A day never ledgered has no state to leave.
    assert!(a.outcome(date(2026, 12, 18), Sent, "").is_err());
}

/// What `sql` reads in a store that held `rows` before it had states, once it is migrated.
fn migrated(rows: &str, sql: &str) -> Vec<(String, String)> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(files::BRAIN);
    let old = BRAIN_ACTIVITY_MIGRATIONS.first(1);
    let conn = db::open(&path, &old, Durability::Full).unwrap();
    conn.execute_batch(rows).unwrap();
    drop(conn);
    let conn = db::open(&path, BRAIN_ACTIVITY_MIGRATIONS, Durability::Full).unwrap();
    let mut st = conn.prepare(sql).unwrap();
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    rows.map(Result::unwrap).collect()
}

fn pairs(all: &[(&str, &str)]) -> Vec<(String, String)> {
    all.iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

#[test]
fn the_backfill_reads_each_old_outcome() {
    let states = migrated(
        "INSERT INTO activity_sends(day, at, body, signature, outcome) VALUES
            ('2026-12-01', 't', x'00', 's', 'pending'),
            ('2026-12-02', 't', x'00', 's', 'sent'),
            ('2026-12-03', 't', x'00', 's', 'refused: 400'),
            ('2026-12-04', 't', x'00', 's', 'failed: 503'),
            ('2026-12-05', 't', x'00', 's', 'failed: TimedOut');",
        "SELECT outcome, state FROM activity_sends ORDER BY day",
    );
    assert_eq!(
        states,
        pairs(&[
            ("pending", "pending"),
            ("sent", "sent"),
            ("refused: 400", "refused"),
            ("failed: 503", "failed"),
            ("failed: TimedOut", "failed"),
        ])
    );
}

#[test]
fn the_backfill_reads_each_old_slip() {
    let states = migrated(
        "INSERT INTO slips(at, source, kind, ask, room, asker, owes, asked_at, title, rel,
                           posting, posted) VALUES
            ('t', 'daemon', 'unshown', 'waiting', 'r', 'a', 'o', 't', 't', 'r', NULL, NULL),
            ('t', 'daemon', 'unshown', 'cut', 'r', 'a', 'o', 't', 't', 'r', 'r', NULL),
            ('t', 'daemon', 'unshown', 'done', 'r', 'a', 'o', 't', 't', 'r', 'r', 't'),
            ('t', 'daemon', 'unanswered', 'shadow', 'r', 'a', 'o', 't', 't', 'r', NULL, NULL),
            ('t', 'cli', 'reported', 'told', 'r', 'a', 'o', 't', 't', 'r', NULL, NULL);",
        "SELECT ask, state FROM slips ORDER BY id",
    );
    assert_eq!(
        states,
        pairs(&[
            ("waiting", "pending"),
            ("cut", "posting"),
            ("done", "posted"),
            ("shadow", "kept"),
            ("told", "kept"),
        ])
    );
}

#[test]
fn an_unanswered_slip_cannot_be_marked_posted() {
    let (_d, a) = store();
    let at: Timestamp = "2026-12-06T07:30:00Z".parse().unwrap();
    for kind in ["unanswered", "reported"] {
        let id = a.record_slip(at, &slip("ask-1", kind)).unwrap().unwrap();
        assert!(a.mark_slip_posted(id, at).is_err(), "{kind}");
        assert!(a.mark_slip_posting(id, Some("room")).is_err(), "{kind}");
    }
    let kept = a.slips().unwrap();
    assert!(
        kept.iter()
            .all(|s| s.posted.is_none() && s.posting.is_none())
    );
}

#[test]
fn a_posted_slip_cannot_go_back_to_posting() {
    let (_d, a) = store();
    let at: Timestamp = "2026-12-06T07:30:00Z".parse().unwrap();
    let id = a
        .record_slip(at, &slip("ask-1", "unshown"))
        .unwrap()
        .unwrap();
    a.mark_slip_posting(id, Some("room")).unwrap();
    a.mark_slip_posted(id, at).unwrap();
    assert!(a.mark_slip_posting(id, Some("elsewhere")).is_err());
    assert!(a.mark_slip_posting(id, None).is_err());
    let slip = a.slips().unwrap().remove(0);
    assert_eq!((slip.posting, slip.posted), (None, Some(at)));
}

#[test]
fn a_waiting_slip_cannot_be_marked_posted() {
    let (_d, a) = store();
    let at: Timestamp = "2026-12-06T07:30:00Z".parse().unwrap();
    let id = a
        .record_slip(at, &slip("ask-1", "unshown"))
        .unwrap()
        .unwrap();
    assert!(a.mark_slip_posted(id, at).is_err());
    assert_eq!(a.slips().unwrap()[0].state, SlipState::Pending);
}

#[test]
fn a_day_in_a_state_brain_does_not_know_is_an_error() {
    let (dir, a) = ledgered(&[(Sent, "")]);
    let raw = rusqlite::Connection::open(dir.path().join(files::BRAIN)).unwrap();
    raw.execute_batch("PRAGMA ignore_check_constraints = ON")
        .unwrap();
    for unknown in ["lost", "Sent", "refused: 400", ""] {
        raw.execute("UPDATE activity_sends SET state = ?1", [unknown])
            .unwrap();
        for read in [a.send(SENT_ON).map(drop), a.sends().map(drop)] {
            let said = format!("{:#}", read.unwrap_err());
            let why = format!("activity_sends.state holds {unknown:?}");
            assert!(said.contains(&why), "{said}");
        }
    }
}

/// One in a state brain does not know is never posted, and is no reason to post no other.
#[test]
fn a_slip_in_a_state_brain_does_not_know_is_an_error() {
    let (dir, a) = store();
    let at: Timestamp = "2026-12-06T07:30:00Z".parse().unwrap();
    for ask in ["ask-1", "ask-2"] {
        a.record_slip(at, &slip(ask, "unshown")).unwrap();
    }
    let raw = rusqlite::Connection::open(dir.path().join(files::BRAIN)).unwrap();
    raw.execute_batch("PRAGMA ignore_check_constraints = ON")
        .unwrap();
    for unknown in ["lost", "Posted", "failed", ""] {
        raw.execute("UPDATE slips SET state = ?1 WHERE ask = 'ask-1'", [unknown])
            .unwrap();
        let said = format!("{:#}", a.slips().unwrap_err());
        let why = format!("slips.state holds {unknown:?}");
        assert!(said.contains(&why), "{said}");
        let unposted = a.unposted_slips().unwrap();
        let asks: Vec<&str> = unposted.iter().map(|s| s.ask.as_str()).collect();
        assert_eq!(asks, ["ask-2"], "{unknown:?}");
    }
}
