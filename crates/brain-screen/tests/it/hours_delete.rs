//! What a delete takes, and only that: not time after now, not a row a crash left open, not the
//! undecided time before its range, and not a record kept before the range was. Every client,
//! app and title here is made up.

use brain_hours::Signals;
use brain_index::files;
use brain_screen::ToHours;
use rusqlite::Connection;

use crate::hours::{MIN, World, forget_to, monday, now, seg, typed};

const HOUR: i64 = 3_600;
const DAY: i64 = 24 * HOUR;

/// Each span: start and end in seconds, and client.
fn spans(w: &World) -> Vec<(i64, i64, Option<String>)> {
    let conn = Connection::open(w.dirs.data.join(files::BRAIN)).unwrap();
    let mut stmt = conn
        .prepare(
            "SELECT start_ms / 1000, end_ms / 1000, client_id FROM hour_spans ORDER BY start_ms",
        )
        .unwrap();
    let rows = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap();
    rows.map(Result::unwrap).collect()
}

/// The planned `--today`: 04:00 to 04:00, asked at noon.
#[test]
fn a_delete_to_the_end_of_the_day_keeps_what_comes_after() {
    let w = World::new();
    let noon = now() / 1000;
    let to = forget_to(&w.hours);
    w.store
        .forget(noon - 8 * HOUR, noon + 16 * HOUR, &to, now())
        .unwrap();
    w.closed(
        seg("test.notes", "Moonbeam", "", noon + HOUR),
        4,
        Signals::default(),
    );
    assert_eq!(
        spans(&w),
        [(noon + HOUR, noon + HOUR + 4 * MIN, Some("c1".into()))]
    );
}

#[test]
fn a_delete_does_not_count_a_row_left_open_by_a_crash() {
    let w = World::new();
    w.store
        .open_segment(&seg("test.notes", "Moonbeam", "", monday()))
        .unwrap();
    let friday = monday() + 4 * DAY;
    let gone = w
        .store
        .forget(friday, friday + HOUR, &forget_to(&w.hours), now());
    assert_eq!(gone.unwrap(), 1);
    assert_eq!(spans(&w), []);
}

/// A row a crash left open, with the capture going on after: it ends where the next began.
#[test]
fn a_row_left_open_by_a_crash_ends_where_the_next_began() {
    let w = World::new();
    w.store
        .open_segment(&seg("test.notes", "Moonbeam", "", monday()))
        .unwrap();
    w.closed(
        seg("test.other", "inbox", "", monday() + 10 * MIN),
        4,
        Signals::default(),
    );
    let friday = monday() + 4 * DAY;
    w.store
        .forget(friday, friday + HOUR, &forget_to(&w.hours), now())
        .unwrap();
    let on_it: Vec<_> = spans(&w).into_iter().filter(|s| s.2.is_some()).collect();
    assert_eq!(on_it.last().map(|s| s.1), Some(monday() + 10 * MIN));
}

/// A terminal closed before its turn was read, the last part of it deleted: the time before the
/// range is still read once the turn is.
#[test]
fn a_delete_keeps_the_undecided_time_before_its_range() {
    let w = World::new();
    let terminals = ["test.term".to_string()];
    let to = ToHours {
        terminals: &terminals,
        ..forget_to(&w.hours)
    };
    let id = w
        .store
        .open_segment(&seg("test.term", "zsh", "", monday()))
        .unwrap();
    w.store
        .close_segment(id, monday() + 10 * MIN, &to, now())
        .unwrap();
    w.store
        .forget(monday() + 5 * MIN, monday() + 15 * MIN, &to, now())
        .unwrap();
    assert_eq!(spans(&w), []);

    let turn = typed(Some(&w.repo), None);
    let read = move |_| Ok(turn.clone());
    let to = ToHours {
        signals: &read,
        ..to
    };
    w.store.place_again(&to, now()).unwrap();
    assert_eq!(
        spans(&w),
        [(monday(), monday() + 5 * MIN, Some("c1".into()))]
    );
}

/// A daily copy made before the hours kept the ranges taken back.
#[test]
fn a_delete_reaches_a_record_from_before_the_forgotten_table() {
    let w = World::new();
    w.closed(
        seg("test.notes", "Moonbeam", "", monday()),
        4,
        Signals::default(),
    );
    let today = "2027-01-06".parse().unwrap();
    assert!(brain_index::store::copy_today(&w.dirs.data, today).unwrap());
    let copies = w.dirs.data.join(files::BRAIN_COPIES);
    let copy = std::fs::read_dir(copies)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    Connection::open(&copy)
        .unwrap()
        .execute_batch("DROP TABLE forgotten")
        .unwrap();

    let to = forget_to(&w.hours);
    w.store
        .forget(monday(), monday() + 5 * MIN, &to, now())
        .unwrap();
    let held: i64 = Connection::open(&copy)
        .unwrap()
        .query_row("SELECT count(*) FROM hour_spans", [], |r| r.get(0))
        .unwrap();
    assert_eq!(held, 0);
}
