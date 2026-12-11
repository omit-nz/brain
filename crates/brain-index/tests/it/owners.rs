use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use brain_index::activity::Activity;
use brain_index::db::{self, Durability};
use brain_index::files;
use brain_index::owners::{
    BURST, Begun, DAY_MACHINE, DAY_ROOM, GRACE, How, Owner, RUN_LIMIT, SLOTS,
};
use brain_index::store::{MIGRATIONS, Store};
use jiff::{SignedDuration, Timestamp};

fn store() -> (tempfile::TempDir, Store) {
    let data = tempfile::tempdir().unwrap();
    drop(
        db::open(
            &data.path().join(files::STORE),
            MIGRATIONS,
            Durability::Full,
        )
        .unwrap(),
    );
    let store = Store::open(data.path()).unwrap();
    (data, store)
}

fn activity() -> (tempfile::TempDir, Activity) {
    let dir = tempfile::tempdir().unwrap();
    let a = Activity::open(&dir.path().join("activity.db")).unwrap();
    (dir, a)
}

fn owner(room: &str, reader: &str, start: &[&str]) -> Owner {
    Owner {
        room: room.into(),
        reader: reader.into(),
        name_key: reader.to_lowercase(),
        folder: PathBuf::from("/work/app"),
        repo: PathBuf::from("/work/app/.git"),
        start: start.iter().map(|s| s.to_string()).collect(),
        env: BTreeMap::from([("A".to_string(), "1".to_string())]),
        declared: "2026-12-11T08:00:00.75Z".parse().unwrap(),
    }
}

fn day_start() -> Timestamp {
    "2026-12-11T00:00:00Z".parse().unwrap()
}

fn minutes(n: i64) -> SignedDuration {
    SignedDuration::from_mins(n)
}

/// `begin_run` for `room` at `at`, ended `done` when it ran.
fn run(a: &Activity, room: &str, at: Timestamp) -> Begun {
    let (begun, _) = a
        .begin_run(room, &["post".to_string()], at, day_start())
        .unwrap();
    if let Begun::Run { id } = begun {
        a.end_run(id, How::Done, Some(0), at + minutes(1)).unwrap();
    }
    begun
}

#[test]
fn owner_limits_are_the_rulings() {
    assert_eq!(RUN_LIMIT, Duration::from_secs(600));
    assert_eq!(GRACE, Duration::from_secs(10));
    assert_eq!(BURST, (3, Duration::from_secs(600)));
    assert_eq!(DAY_ROOM, 10);
    assert_eq!(DAY_MACHINE, 30);
    assert_eq!(SLOTS, 2);
}

#[test]
fn a_new_owner_for_a_room_replaces_the_old_one() {
    let (_data, s) = store();
    s.set_owner(&owner("app", "Builder", &["agent", "one"]))
        .unwrap();
    s.set_owner(&owner("app", "Builder", &["agent", "two"]))
        .unwrap();
    let owners = s.owners().unwrap();
    assert_eq!(owners.len(), 1);
    let got = &owners[0];
    assert_eq!(got.start, ["agent", "two"]);
    assert_eq!(got.env["A"], "1");
    assert_eq!(got.repo, PathBuf::from("/work/app/.git"));
    assert_eq!(got.declared, "2026-12-11T08:00:00Z".parse().unwrap());
    assert!(s.remove_owner("app").unwrap());
    assert!(!s.remove_owner("app").unwrap());
    assert!(s.owners().unwrap().is_empty());
}

#[test]
fn two_owners_cannot_share_a_name() {
    let (_data, s) = store();
    s.set_owner(&owner("app", "Builder", &["agent"])).unwrap();
    let err = s
        .set_owner(&owner("site", "builder", &["other"]))
        .unwrap_err();
    // The holder is named as it was stored, not as the refused owner spells it.
    assert!(
        err.to_string().starts_with("Builder already owns room app"),
        "{err:#}"
    );
    let owners = s.owners().unwrap();
    assert_eq!(owners.len(), 1);
    assert_eq!(owners[0].room, "app");
}

#[test]
fn the_eleventh_run_of_a_day_is_over_the_limit_once() {
    let (_dir, a) = activity();
    let first = day_start() + minutes(60);
    for i in 0..10 {
        assert!(matches!(
            run(&a, "app", first + minutes(11 * i)),
            Begun::Run { .. }
        ));
    }
    let late = first + minutes(11 * 10);
    assert!(matches!(
        run(&a, "app", late),
        Begun::OverDay { first: true }
    ));
    assert!(matches!(
        run(&a, "app", late + minutes(11)),
        Begun::OverDay { first: false }
    ));
    let last = a.last_runs().unwrap();
    assert_eq!(last.len(), 1);
    assert_eq!(last[0].how, How::OverDay);
    assert_eq!(a.started_since("app", day_start()).unwrap(), 10);
}

#[test]
fn thirty_runs_on_the_machine_stop_every_room() {
    let (_dir, a) = activity();
    let first = day_start() + minutes(60);
    for i in 0..30 {
        let room = ["a", "b", "c"][i as usize % 3];
        assert!(matches!(
            run(&a, room, first + minutes(5 * i)),
            Begun::Run { .. }
        ));
    }
    assert!(matches!(
        run(&a, "d", first + minutes(5 * 30)),
        Begun::OverDay { first: true }
    ));
}

#[test]
fn a_fourth_run_in_ten_minutes_is_a_burst_and_leaves_no_row() {
    let (_dir, a) = activity();
    let first = day_start() + minutes(60);
    for i in 0..3 {
        assert!(matches!(
            run(&a, "app", first + minutes(i)),
            Begun::Run { .. }
        ));
    }
    assert!(matches!(run(&a, "app", first + minutes(3)), Begun::Burst));
    assert_eq!(a.started_since("app", first - minutes(1)).unwrap(), 3);
    assert_eq!(a.started_since("app", first).unwrap(), 2);
    assert_eq!(a.started_since("app", first + minutes(2)).unwrap(), 0);
    // Ten minutes after the first, it has left the window.
    assert!(matches!(
        run(&a, "app", first + minutes(10)),
        Begun::Run { .. }
    ));
}

#[test]
fn a_new_day_starts_the_count_again() {
    let (_dir, a) = activity();
    let first = day_start() + minutes(60);
    for i in 0..10 {
        run(&a, "app", first + minutes(11 * i));
    }
    assert!(matches!(
        run(&a, "app", first + minutes(110)),
        Begun::OverDay { .. }
    ));
    let tomorrow = day_start() + SignedDuration::from_hours(24);
    let on = |at: Timestamp| {
        let (begun, _) = a
            .begin_run("app", &["post".to_string()], at, tomorrow)
            .unwrap();
        if let Begun::Run { id } = begun {
            a.end_run(id, How::Done, Some(0), at).unwrap();
        }
        begun
    };
    for i in 0..10 {
        assert!(matches!(
            on(tomorrow + minutes(1 + 11 * i)),
            Begun::Run { .. }
        ));
    }
    // The day's refusal is said again on the new day.
    assert!(matches!(
        on(tomorrow + minutes(200)),
        Begun::OverDay { first: true }
    ));
}

#[test]
fn a_running_row_left_by_a_killed_run_is_ended_failed() {
    let (dir, a) = activity();
    let at = day_start() + minutes(60);
    let (Begun::Run { id }, stale) = a
        .begin_run("app", &["p1".to_string()], at, day_start())
        .unwrap()
    else {
        panic!("not a run");
    };
    assert!(stale.is_empty());
    a.started(id, 42, Some("t".into())).unwrap();
    let (Begun::Run { .. }, stale) = a
        .begin_run("app", &["p2".to_string()], at + minutes(11), day_start())
        .unwrap()
    else {
        panic!("not a run");
    };
    assert_eq!(stale, [(42, "t".to_string())]);
    let last = a.last_runs().unwrap();
    assert_eq!(last.len(), 1);
    assert_eq!(last[0].how, How::Running);
    assert_eq!(last[0].listed, ["p2"]);
    let killed: (String, Option<String>) =
        rusqlite::Connection::open(dir.path().join("activity.db"))
            .unwrap()
            .query_row("SELECT how, ended FROM runs WHERE id = ?1", [id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
    assert_eq!(
        killed,
        ("failed".into(), Some("2026-12-11T01:11:00Z".into()))
    );
    // A run killed before its group was recorded has none to stop.
    let (Begun::Run { .. }, stale) = a
        .begin_run("app", &["p3".to_string()], at + minutes(22), day_start())
        .unwrap()
    else {
        panic!("not a run");
    };
    assert!(stale.is_empty());
}

/// A run killed as the day's last leaves its group to stop, whatever the next begin decides.
#[test]
fn a_killed_runs_group_is_handed_back_when_the_day_is_over() {
    let (_dir, a) = activity();
    let first = day_start() + minutes(60);
    for i in 0..9 {
        run(&a, "app", first + minutes(11 * i));
    }
    let tenth = first + minutes(11 * 9);
    let (Begun::Run { id }, _) = a
        .begin_run("app", &["p".to_string()], tenth, day_start())
        .unwrap()
    else {
        panic!("not a run");
    };
    a.started(id, 42, Some("t".into())).unwrap();
    let (begun, stale) = a
        .begin_run("app", &["p".to_string()], tenth + minutes(11), day_start())
        .unwrap();
    assert!(matches!(begun, Begun::OverDay { first: true }), "{begun:?}");
    assert_eq!(stale, [(42, "t".to_string())]);
}

/// So is one killed in a burst.
#[test]
fn a_killed_runs_group_is_handed_back_in_a_burst() {
    let (_dir, a) = activity();
    let first = day_start() + minutes(60);
    run(&a, "app", first);
    run(&a, "app", first + minutes(1));
    let (Begun::Run { id }, _) = a
        .begin_run("app", &["p".to_string()], first + minutes(2), day_start())
        .unwrap()
    else {
        panic!("not a run");
    };
    a.started(id, 42, Some("t".into())).unwrap();
    let (begun, stale) = a
        .begin_run("app", &["p".to_string()], first + minutes(3), day_start())
        .unwrap();
    assert!(matches!(begun, Begun::Burst), "{begun:?}");
    assert_eq!(stale, [(42, "t".to_string())]);
}

#[test]
fn last_runs_holds_each_rooms_newest() {
    let (_dir, a) = activity();
    let at = day_start() + minutes(60);
    run(&a, "a", at);
    run(&a, "b", at + minutes(1));
    let (Begun::Run { id }, _) = a
        .begin_run("a", &["p".to_string()], at + minutes(11), day_start())
        .unwrap()
    else {
        panic!("not a run");
    };
    a.end_run(id, How::Failed, Some(1), at + minutes(12))
        .unwrap();
    let last = a.last_runs().unwrap();
    let got: Vec<(&str, How)> = last.iter().map(|r| (r.room.as_str(), r.how)).collect();
    assert_eq!(got, [("a", How::Failed), ("b", How::Done)]);
}

#[test]
fn a_kept_run_is_marked() {
    let (_dir, a) = activity();
    let at = day_start() + minutes(60);
    let (Begun::Run { id }, _) = a
        .begin_run("app", &["p".to_string()], at, day_start())
        .unwrap()
    else {
        panic!("not a run");
    };
    a.end_run(id, How::Blocked, Some(0), at + minutes(2))
        .unwrap();
    a.kept(id, "/c", 6000).unwrap();
    let last = a.last_runs().unwrap();
    assert_eq!(last[0].kept.as_deref(), Some("/c"));
    assert_eq!(last[0].kept_bytes, 6000);
    assert_eq!(last[0].how, How::Blocked);
    assert_eq!(last[0].exit, Some(0));
    assert_eq!(last[0].ended, Some(at + minutes(2)));
}

#[test]
fn a_copys_clean_commit_is_kept_per_copy() {
    let (_dir, a) = activity();
    assert_eq!(a.checked("/c").unwrap(), None);
    a.set_checked("/c", "one").unwrap();
    a.set_checked("/d", "two").unwrap();
    a.set_checked("/c", "three").unwrap();
    assert_eq!(a.checked("/c").unwrap().as_deref(), Some("three"));
    assert_eq!(a.checked("/d").unwrap().as_deref(), Some("two"));
}

#[test]
fn two_begins_at_once_never_both_pass_a_limit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("activity.db");
    let a = Activity::open(&path).unwrap();
    let first = day_start() + minutes(60);
    for (room, n) in [("a", 10), ("b", 10), ("c", 9)] {
        for i in 0..n {
            run(&a, room, first + minutes(11 * i));
        }
    }
    let gate = dir.path().join("gate");
    std::fs::write(&gate, "").unwrap();
    // Each test runs in a process of its own, and no other thread reads the environment here.
    unsafe { std::env::set_var("BRAIN_TEST_BEGIN_GATE", &gate) };
    let at = first + minutes(200);
    let parked = {
        let path = path.clone();
        std::thread::spawn(move || {
            Activity::open(&path)
                .unwrap()
                .begin_run("d", &["p".to_string()], at, day_start())
        })
    };
    let waiting = gate.with_extension("waiting");
    while !waiting.exists() {
        std::thread::sleep(Duration::from_millis(5));
    }
    // The park is timed from when the second begin starts, however late its thread is scheduled.
    let ready = std::sync::Arc::new(std::sync::Barrier::new(2));
    let second = {
        let path = path.clone();
        let ready = ready.clone();
        std::thread::spawn(move || {
            ready.wait();
            let started = Instant::now();
            let begun =
                Activity::open(&path)
                    .unwrap()
                    .begin_run("e", &["p".to_string()], at, day_start());
            (begun, started.elapsed())
        })
    };
    ready.wait();
    std::thread::sleep(Duration::from_millis(200));
    std::fs::remove_file(&waiting).unwrap();
    let (parked, _) = parked.join().unwrap().unwrap();
    let (second, waited) = second.join().unwrap();
    let (second, _) = second.unwrap();
    assert!(matches!(parked, Begun::Run { .. }), "{parked:?}");
    assert!(
        matches!(second, Begun::OverDay { first: true }),
        "{second:?}"
    );
    assert!(waited >= Duration::from_millis(150), "{waited:?}");
}

#[test]
fn a_refusal_is_no_run_in_the_days_count() {
    let (_dir, a) = activity();
    let first = day_start() + minutes(60);
    for (room, n) in [("a", 10), ("b", 10), ("c", 9)] {
        for i in 0..n {
            run(&a, room, first + minutes(11 * i));
        }
    }
    let later = first + minutes(200);
    assert!(matches!(
        run(&a, "a", later),
        Begun::OverDay { first: true }
    ));
    assert!(matches!(run(&a, "d", later), Begun::Run { .. }));
}
