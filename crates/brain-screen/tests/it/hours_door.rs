//! The hours a close, a move and a delete at the screen store's door leave behind: each guard
//! with the case that would count time twice, keep a span of a deleted segment, or lose time.
//! Every client, app and title here is made up.

use std::cell::RefCell;
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use brain_hours::{AppType, Hours, Signals, Source, Span};
use brain_screen::{Store, took_over};

use crate::hours::{MIN, TestKey, World, forget_to, monday, now, older, seg, tz};

fn moonbeam(at: i64) -> brain_screen::NewSegment {
    seg("test.notes", "Moonbeam", "", at)
}

fn none(_: i64) -> anyhow::Result<Signals> {
    Ok(Signals::default())
}

/// Every span's key that starts `prefix`.
fn keys(w: &World, prefix: &str) -> Vec<String> {
    let keyed = w.keyed().into_iter().map(|(key, ..)| key);
    keyed.filter(|key| key.starts_with(prefix)).collect()
}

#[test]
fn a_delete_during_a_close_leaves_no_span() {
    let w = World::new();
    let id = w.store.open_segment(&moonbeam(monday())).unwrap();
    // A second door, as a `brain screen forget` beside the daemon, opened before the close.
    let other = Store::open(&w.dirs, &TestKey).unwrap();
    let hours = Hours::open_in(&w.dirs.data, tz()).unwrap();
    let other = RefCell::new(Some((other, hours)));
    let forgetting: RefCell<Option<JoinHandle<usize>>> = RefCell::new(None);
    let (started, start) = mpsc::channel();
    let signals = |_| {
        if let Some((store, hours)) = other.borrow_mut().take() {
            let started = started.clone();
            *forgetting.borrow_mut() = Some(thread::spawn(move || {
                started.send(()).unwrap();
                store
                    .forget(monday(), monday() + 10 * MIN, &forget_to(&hours), now())
                    .unwrap()
            }));
            start.recv().unwrap();
            thread::sleep(Duration::from_millis(300));
        }
        Ok(Signals::default())
    };
    let to = w.to(&signals);
    w.store
        .close_segment(id, monday() + 4 * MIN, &to, now())
        .unwrap();
    let gone = forgetting.borrow_mut().take().unwrap().join().unwrap();
    assert_eq!(gone, 1);
    assert_eq!(w.ends(), Vec::new());
    assert_eq!(w.spans(), Vec::new());
}

#[test]
fn a_delete_reaches_the_segment_still_open() {
    let w = World::new();
    let id = w
        .store
        .open_segment(&moonbeam(monday() + 12 * MIN))
        .unwrap();
    let gone = w
        .store
        .forget(
            monday() + 10 * MIN,
            monday() + 20 * MIN,
            &forget_to(&w.hours),
            now(),
        )
        .unwrap();
    assert_eq!(gone, 1);
    let to = w.to(&none);
    let placed = w.store.close_segment(id, monday() + 20 * MIN, &to, now());
    assert_eq!(placed.unwrap(), 0);
    assert_eq!(w.ends(), Vec::new());
    assert_eq!(w.spans(), Vec::new());
}

/// A window in front for fourteen minutes, its last ten deleted: the four before stay counted.
#[test]
fn a_delete_keeps_the_time_of_an_open_segment_before_its_range() {
    let w = World::new();
    let id = w.store.open_segment(&moonbeam(monday())).unwrap();
    let gone = w
        .store
        .forget(
            monday() + 4 * MIN,
            monday() + 14 * MIN,
            &forget_to(&w.hours),
            now(),
        )
        .unwrap();
    assert_eq!(gone, 0);
    assert_eq!(w.ends(), [Some(monday() + 4 * MIN)]);
    let kept: Vec<_> = w.keyed().into_iter().map(|(_, s, e)| (s, e)).collect();
    assert_eq!(kept, [(monday() * 1000, (monday() + 4 * MIN) * 1000)]);
    let to = w.to(&none);
    assert_eq!(
        w.store
            .close_segment(id, monday() + 20 * MIN, &to, now())
            .unwrap(),
        0
    );
}

#[test]
fn a_segment_that_ends_where_the_range_starts_stays() {
    let w = World::new();
    w.closed(moonbeam(monday()), 5, Signals::default());
    let gone = w
        .store
        .forget(
            monday() + 5 * MIN,
            monday() + 10 * MIN,
            &forget_to(&w.hours),
            now(),
        )
        .unwrap();
    assert_eq!(gone, 0);
    assert_eq!(w.ends().len(), 1);
}

/// The person asked for that time to be gone, so their own moves and imports in it go too.
#[test]
fn a_screen_delete_removes_the_persons_own_moves_and_imports_in_its_span() {
    let w = World::new();
    for (key, source, at) in [
        ("person:1", Source::Person, monday()),
        ("import:1", Source::Import, monday() + 5 * MIN),
        ("person:2", Source::Person, monday() + 30 * MIN),
    ] {
        let span = Span {
            key: key.into(),
            start_ms: at * 1000,
            end_ms: (at + 5 * MIN) * 1000,
            client_id: Some("c1".into()),
            project_id: None,
            out: false,
            app_type: AppType::Other,
            source,
            rule: None,
            written_at_ms: now(),
        };
        w.hours.put_span(&span).unwrap();
    }
    w.store
        .forget(monday(), monday() + 10 * MIN, &forget_to(&w.hours), now())
        .unwrap();
    assert_eq!(keys(&w, ""), ["person:2"]);
}

#[test]
fn a_moved_row_longer_than_a_day_places_nothing() {
    let w = World::new();
    let at = monday() - 2 * 86_400;
    let to = w.to(&none);
    let moved = w
        .store
        .move_in(
            &older(1, "long"),
            &moonbeam(at),
            at + 30 * 3_600,
            &to,
            now(),
        )
        .unwrap();
    assert!(moved);
    assert_eq!(w.ends().len(), 1);
    assert_eq!(w.spans(), Vec::new());
}

#[test]
fn the_takeover_time_stays_at_the_first_close() {
    let w = World::new();
    w.closed(moonbeam(monday()), 4, Signals::default());
    w.closed(moonbeam(monday() + 60 * MIN), 4, Signals::default());
    assert_eq!(took_over(&w.hours).unwrap(), Some(monday() * 1000));
    // A row of the older capture over brain's own time counts nothing.
    let at = monday() + 10 * MIN;
    let to = w.to(&none);
    w.store
        .move_in(&older(1, "late"), &moonbeam(at), at + 2 * MIN, &to, now())
        .unwrap();
    assert_eq!(keys(&w, "seg:old"), Vec::<String>::new());
}

#[test]
fn closing_a_closed_segment_changes_nothing() {
    let w = World::new();
    let id = w.closed(moonbeam(monday()), 4, Signals::default());
    let to = w.to(&none);
    let placed = w.store.close_segment(id, monday() + 9 * MIN, &to, now());
    assert_eq!(placed.unwrap(), 0);
    assert_eq!(w.ends(), [Some(monday() + 4 * MIN)]);
    assert_eq!(w.spans().len(), 1);
}

#[test]
fn a_row_moved_twice_is_one_segment() {
    let w = World::new();
    let at = monday() - 86_400;
    let to = w.to(&none);
    let mut moved = Vec::new();
    for _ in 0..2 {
        let row = w
            .store
            .move_in(&older(1, "twice"), &moonbeam(at), at + 60, &to, now());
        moved.push(row.unwrap());
    }
    assert_eq!(moved, [true, false]);
    assert_eq!(w.ends().len(), 1);
}

#[test]
fn a_moved_row_across_the_takeover_counts_up_to_it() {
    let w = World::new();
    w.closed(moonbeam(monday()), 4, Signals::default());
    let at = monday() - 10 * MIN;
    let to = w.to(&none);
    w.store
        .move_in(
            &older(1, "across"),
            &moonbeam(at),
            monday() + MIN,
            &to,
            now(),
        )
        .unwrap();
    let old: Vec<(i64, i64)> = w
        .keyed()
        .into_iter()
        .filter(|(key, ..)| key.starts_with("seg:old"))
        .map(|(_, start, end)| (start / 1000, end / 1000))
        .collect();
    assert_eq!(old, [(at, at + 5 * MIN), (at + 5 * MIN, monday())]);
}
