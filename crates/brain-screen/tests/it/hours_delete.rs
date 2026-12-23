//! What a delete takes, and only that: it keeps no time after now as taken back, and takes not a
//! row a crash left open, not the undecided time before its range, and not a record kept before
//! the range was. Every client,
//! app and title here is made up.

use std::cell::Cell;

use brain_hours::{AppType, Signals, Source, Span};
use brain_index::files;
use brain_screen::ToHours;
use rusqlite::Connection;

use crate::hours::{MIN, World, forget_to, monday, now, older, seg, typed};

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

/// A row a crash left open, with no segment after it: it is taken to have run a stretch's
/// longest, not until the delete.
#[test]
fn a_delete_counts_a_stretch_at_most_of_a_row_left_open_by_a_crash() {
    let w = World::new();
    w.store
        .open_segment(&seg("test.notes", "Moonbeam", "", monday()))
        .unwrap();
    let friday = monday() + 4 * DAY;
    let gone = w
        .store
        .forget(friday, friday + HOUR, &forget_to(&w.hours), now());
    assert_eq!(gone.unwrap(), 0);
    let spans = spans(&w);
    assert_eq!(spans.first().map(|s| s.0), Some(monday()));
    assert_eq!(spans.last().map(|s| s.1), Some(monday() + 15 * MIN));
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
    let copy = w.copy();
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

/// A segment closed and counted in two pieces, a minute deleted from its first: the rest of that
/// piece and the second stay.
#[test]
fn a_delete_inside_a_counted_segment_keeps_both_sides() {
    let w = World::new();
    w.closed(
        seg("test.notes", "Moonbeam", "", monday()),
        10,
        Signals::default(),
    );
    let to = forget_to(&w.hours);
    w.store
        .forget(monday() + MIN, monday() + 2 * MIN, &to, now())
        .unwrap();
    let parts: Vec<_> = spans(&w)
        .into_iter()
        .map(|s| ((s.0 - monday()) / MIN, (s.1 - monday()) / MIN))
        .collect();
    assert_eq!(parts, [(0, 1), (2, 5), (5, 10)]);
}

/// A row moved in 30 hours long, refused then, is not counted once a delete shortens it.
#[test]
fn a_delete_does_not_count_a_moved_row_that_was_refused() {
    let w = World::new();
    let at = monday() - 2 * DAY;
    let none = |_| Ok(Signals::default());
    let to = w.to(&none);
    let long = seg("test.notes", "Moonbeam", "", at);
    assert!(
        w.store
            .move_in(&older(1, "long"), &long, at + 30 * HOUR, &to, now())
            .unwrap()
    );
    w.store
        .forget(at + 2 * HOUR, at + 3 * HOUR, &to, now())
        .unwrap();
    assert_eq!(spans(&w), []);
}

#[test]
fn a_delete_wholly_after_now_takes_nothing() {
    let w = World::new();
    let at = now() / 1000;
    w.store
        .open_segment(&seg("test.notes", "Moonbeam", "", at - 60))
        .unwrap();
    let to = forget_to(&w.hours);
    assert_eq!(
        w.store
            .forget(at + HOUR, at + 2 * HOUR, &to, now())
            .unwrap(),
        0
    );
    assert_eq!(w.ends(), [None]);
    let conn = Connection::open(w.dirs.data.join(files::BRAIN)).unwrap();
    let kept: i64 = conn
        .query_row("SELECT count(*) FROM forgotten", [], |r| r.get(0))
        .unwrap();
    assert_eq!(kept, 0);
}

/// An undecided terminal left open, the next segment after the range: it ends at the range.
#[test]
fn an_open_row_ends_at_the_range_when_the_next_began_later() {
    let w = World::new();
    let terminals = ["test.term".to_string()];
    let to = ToHours {
        terminals: &terminals,
        ..forget_to(&w.hours)
    };
    w.store
        .open_segment(&seg("test.term", "zsh", "", monday()))
        .unwrap();
    w.closed(
        seg("test.other", "inbox", "", monday() + 10 * MIN),
        4,
        Signals::default(),
    );
    w.store
        .forget(monday() + 2 * MIN, monday() + 4 * MIN, &to, now())
        .unwrap();
    let turn = typed(Some(&w.repo), None);
    let read = move |_| Ok(turn.clone());
    let to = ToHours {
        signals: &read,
        ..to
    };
    w.store.place_again(&to, now()).unwrap();
    let on_it: Vec<_> = spans(&w).into_iter().filter(|s| s.2.is_some()).collect();
    assert_eq!(on_it, [(monday(), monday() + 2 * MIN, Some("c1".into()))]);
}

/// A row moved in from the older capture that began while brain's own was open does not end it.
#[test]
fn a_moved_row_does_not_end_the_open_one() {
    let w = World::new();
    let none = |_| Ok(Signals::default());
    let to = w.to(&none);
    w.store
        .open_segment(&seg("test.notes", "Moonbeam", "", monday()))
        .unwrap();
    let old = seg("test.other", "inbox", "", monday() + 5 * MIN);
    assert!(
        w.store
            .move_in(&older(1, "early"), &old, monday() + 6 * MIN, &to, now())
            .unwrap()
    );
    w.store
        .forget(monday() + 15 * MIN, monday() + 30 * MIN, &to, now())
        .unwrap();
    let conn = Connection::open(w.dirs.data.join(files::BRAIN)).unwrap();
    let own: i64 = conn
        .query_row(
            "SELECT max(end_ms) / 1000 FROM hour_spans WHERE key LIKE 'seg:screen:%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(own, monday() + 15 * MIN);
}

/// Each span of the record or copy at `path`: start and end in minutes from Monday.
fn minutes(path: &std::path::Path) -> Vec<(i64, i64)> {
    let conn = Connection::open(path).unwrap();
    let mut stmt = conn
        .prepare("SELECT start_ms / 1000, end_ms / 1000 FROM hour_spans ORDER BY start_ms")
        .unwrap();
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))
        .unwrap();
    rows.map(|r| r.unwrap())
        .map(|(s, e)| ((s - monday()) / MIN, (e - monday()) / MIN))
        .collect()
}

/// A delete whose hours store fails while it places: the record, today's copy and the segment
/// are as they were.
#[test]
fn a_delete_whose_placing_fails_changes_nothing() {
    let w = World::new();
    w.closed(
        seg("test.notes", "Moonbeam", "", monday()),
        10,
        Signals::default(),
    );
    let copy = w.copy();
    let at = now() + 1;
    let full = format!(
        "CREATE TRIGGER full BEFORE INSERT ON hour_spans WHEN NEW.written_at_ms = {at}
         BEGIN SELECT RAISE(ABORT, 'the disk is full'); END;
         CREATE TRIGGER full_again BEFORE UPDATE ON hour_spans WHEN NEW.written_at_ms = {at}
         BEGIN SELECT RAISE(ABORT, 'the disk is full'); END;"
    );
    let record = w.dirs.data.join(files::BRAIN);
    Connection::open(&record)
        .unwrap()
        .execute_batch(&full)
        .unwrap();

    let to = forget_to(&w.hours);
    assert!(
        w.store
            .forget(monday() + MIN, monday() + 2 * MIN, &to, at)
            .is_err()
    );
    assert_eq!(minutes(&record), [(0, 5), (5, 10)]);
    assert_eq!(minutes(&copy), [(0, 5), (5, 10)]);
    assert_eq!(w.ends(), [Some(monday() + 10 * MIN)]);
}

/// A terminal closed before its turn was read, the last of it deleted while the turns cannot be
/// read: the delete goes through, and a later placing reads the time before the range.
#[test]
fn a_delete_goes_through_when_the_turn_cannot_be_read() {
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
    w.store.place_again(&to, now()).unwrap();

    let fail = |_| anyhow::bail!("the turns cannot be read");
    let failing = ToHours {
        signals: &fail,
        ..to
    };
    let gone = w
        .store
        .forget(monday() + 5 * MIN, monday() + 15 * MIN, &failing, now());
    assert_eq!(gone.unwrap(), 0);
    assert_eq!(w.ends(), [Some(monday() + 5 * MIN)]);
    let record = w.dirs.data.join(files::BRAIN);
    assert_eq!(minutes(&record), []);

    let turn = typed(Some(&w.repo), None);
    let read = move |_| Ok(turn.clone());
    let to = ToHours {
        signals: &read,
        ..to
    };
    w.store.place_again(&to, now()).unwrap();
    assert_eq!(minutes(&record), [(0, 5)]);
}

/// A segment dated after now, as a clock run ahead and set back leaves, goes with a delete
/// that names its time, spans and all.
#[test]
fn a_delete_to_the_end_of_the_day_takes_a_row_dated_after_now() {
    let w = World::new();
    let noon = now() / 1000;
    w.closed(
        seg("test.notes", "Moonbeam", "", noon + HOUR),
        10,
        Signals::default(),
    );
    assert!(!spans(&w).is_empty());
    let copy = w.copy();
    let to = forget_to(&w.hours);
    assert_eq!(
        w.store
            .forget(noon - 8 * HOUR, noon + 16 * HOUR, &to, now())
            .unwrap(),
        1
    );
    assert_eq!(w.ends(), []);
    assert_eq!(spans(&w), []);
    assert_eq!(minutes(&copy), []);
}

/// Brain's own row closed past now, as when the clock was set back: the delete keeps its time
/// before the range rather than taking it whole.
#[test]
fn a_delete_keeps_an_own_row_that_ends_after_now() {
    let w = World::new();
    let at = now() / 1000;
    let to = forget_to(&w.hours);
    let id = w
        .store
        .open_segment(&seg("test.notes", "Moonbeam", "", at - 600))
        .unwrap();
    w.store.close_segment(id, at + 600, &to, now()).unwrap();
    assert_eq!(w.store.forget(at - 300, at - 240, &to, now()).unwrap(), 0);
    assert_eq!(w.ends(), [Some(at - 300)]);
}

/// Today's copy held by another writer: the delete still takes the segment and its spans from
/// the record, and says the copy failed.
#[test]
fn a_delete_with_a_copy_it_cannot_write_still_deletes() {
    let w = World::new();
    w.closed(
        seg("test.notes", "Moonbeam", "", monday()),
        4,
        Signals::default(),
    );
    let copy = w.copy();
    let holder = Connection::open(&copy).unwrap();
    holder.execute_batch("BEGIN EXCLUSIVE").unwrap();

    let to = forget_to(&w.hours);
    assert!(
        w.store
            .forget(monday(), monday() + 5 * MIN, &to, now())
            .is_err()
    );
    assert_eq!(w.ends(), []);
    assert_eq!(minutes(&w.dirs.data.join(files::BRAIN)), []);
}

/// A range that holds no time takes none, from a segment across it either.
#[test]
fn an_empty_range_takes_nothing() {
    let w = World::new();
    w.closed(
        seg("test.notes", "Moonbeam", "", monday()),
        10,
        Signals::default(),
    );
    let to = forget_to(&w.hours);
    let at = monday() + 5 * MIN;
    assert_eq!(w.store.forget(at, at, &to, now()).unwrap(), 0);
    assert_eq!(w.ends(), [Some(monday() + 10 * MIN)]);
}

/// The planned `--today` at noon, today's copy made first: the copy keeps as taken back no time
/// after now either.
#[test]
fn a_delete_to_the_end_of_the_day_keeps_no_time_to_come_in_a_copy() {
    let w = World::new();
    let noon = now() / 1000;
    w.closed(
        seg("test.notes", "Moonbeam", "", noon - HOUR),
        10,
        Signals::default(),
    );
    let copy = w.copy();
    let to = forget_to(&w.hours);
    w.store
        .forget(noon - 8 * HOUR, noon + 16 * HOUR, &to, now())
        .unwrap();
    let kept: i64 = Connection::open(&copy)
        .unwrap()
        .query_row("SELECT max(end_ms) FROM forgotten", [], |r| r.get(0))
        .unwrap();
    assert_eq!(kept, now());
}

/// A row left open a day ahead of now by a clock run ahead and set back, a delete inside it: it
/// is ended at the range, as a closed row there is, not left open to count the deleted minutes.
#[test]
fn a_delete_ends_an_open_row_that_began_after_now() {
    let w = World::new();
    let ahead = now() / 1000 + DAY;
    w.store
        .open_segment(&seg("test.notes", "Moonbeam", "", ahead))
        .unwrap();
    let to = forget_to(&w.hours);
    assert_eq!(
        w.store.forget(ahead + 60, ahead + 120, &to, now()).unwrap(),
        0
    );
    assert_eq!(w.ends(), [Some(ahead + 60)]);
}

/// Brain's first segment, still open, ended by a delete while the turns cannot be read: the
/// takeover is kept all the same, since it needs nothing they say.
#[test]
fn a_delete_whose_turn_cannot_be_read_keeps_the_takeover() {
    let w = World::new();
    w.store
        .open_segment(&seg("test.notes", "Moonbeam", "", monday()))
        .unwrap();
    let fail = |_| anyhow::bail!("the turns cannot be read");
    let failing = ToHours {
        signals: &fail,
        ..forget_to(&w.hours)
    };
    w.store
        .forget(monday() + 5 * MIN, monday() + 15 * MIN, &failing, now())
        .unwrap();
    let since = w.hours.setting("screen_since").unwrap();
    assert_eq!(since, Some((monday() * 1000).to_string()));
}

/// A row moved in from the older capture, 0 to 10 minutes and counted, the last of it deleted:
/// its time before the range stays, since a row once moved in is never moved in again.
#[test]
fn a_delete_keeps_a_moved_rows_time_before_its_range() {
    let w = World::new();
    let none = |_| Ok(Signals::default());
    let to = w.to(&none);
    let row = seg("test.notes", "Moonbeam", "", monday());
    assert!(
        w.store
            .move_in(&older(1, "kept"), &row, monday() + 10 * MIN, &to, now())
            .unwrap()
    );
    let gone = w
        .store
        .forget(monday() + 5 * MIN, monday() + 15 * MIN, &to, now());
    assert_eq!(gone.unwrap(), 0);
    assert_eq!(w.ends(), [Some(monday() + 5 * MIN)]);
}

/// A row moved in from the older capture, ended by a delete while the turns cannot be read: it
/// is not brain's own, so it does not mark when brain's capture took over.
#[test]
fn a_delete_whose_turn_cannot_be_read_keeps_no_takeover_for_a_moved_row() {
    let w = World::new();
    let none = |_| Ok(Signals::default());
    let to = w.to(&none);
    let row = seg("test.notes", "Moonbeam", "", monday());
    assert!(
        w.store
            .move_in(&older(1, "early"), &row, monday() + 10 * MIN, &to, now())
            .unwrap()
    );
    let fail = |_| anyhow::bail!("the turns cannot be read");
    let failing = ToHours {
        signals: &fail,
        ..to
    };
    w.store
        .forget(monday() + 5 * MIN, monday() + 15 * MIN, &failing, now())
        .unwrap();
    assert_eq!(w.ends(), [Some(monday() + 5 * MIN)]);
    assert_eq!(w.hours.setting("screen_since").unwrap(), None);
}

/// Makes a delete's segments fail to commit: each row it ends breaks a deferred key.
const ORPHAN: &str = "CREATE TABLE p(id INTEGER PRIMARY KEY);
    CREATE TABLE c(p REFERENCES p DEFERRABLE INITIALLY DEFERRED);
    CREATE TRIGGER orphan AFTER UPDATE ON screen_segments BEGIN INSERT INTO c VALUES (1); END;";

/// What a run begun between a delete's two commits writes: its mark and its run token.
const MEANWHILE: &str = "a run begun meanwhile";

/// A closed segment 0 to 10 minutes and one still open from 2, then `then`, then a delete of
/// minutes 5 to 15 whose first reading of the turns fails, so it owes a placing, and whose
/// later ones write what a run begun meanwhile writes. What the delete gave, and what `then` did.
fn owing<T>(w: &World, then: impl FnOnce() -> T) -> (anyhow::Result<usize>, T) {
    w.closed(
        seg("test.notes", "Moonbeam", "", monday()),
        10,
        Signals::default(),
    );
    w.store
        .open_segment(&seg("test.other", "inbox", "", monday() + 2 * MIN))
        .unwrap();
    let made = then();
    let calls = Cell::new(0);
    let signals = |_| {
        calls.set(calls.get() + 1);
        if calls.get() == 1 {
            anyhow::bail!("the turns cannot be read");
        }
        w.hours.set_setting("screen_placed_by", Some(MEANWHILE))?;
        w.hours.set_setting("screen_placing", Some("1"))?;
        Ok(Signals::default())
    };
    let to = ToHours {
        signals: &signals,
        ..forget_to(&w.hours)
    };
    let gone = w
        .store
        .forget(monday() + 5 * MIN, monday() + 15 * MIN, &to, now());
    assert!(calls.get() > 1);
    (gone, made)
}

/// The marks a run writes, as the hours hold them.
fn marks(w: &World) -> (Option<String>, Option<String>) {
    let by = w.hours.setting("screen_placed_by").unwrap();
    (by, w.hours.setting("screen_placing").unwrap())
}

/// A refusal in `brain.db` to let go of the setting `key` while one is held.
fn held(w: &World, key: &str) {
    let refuse = format!(
        "CREATE TRIGGER held BEFORE DELETE ON settings WHEN OLD.key = '{key}'
         BEGIN SELECT RAISE(ABORT, 'the hours are held'); END;"
    );
    let record = Connection::open(w.dirs.data.join(files::BRAIN)).unwrap();
    record.execute_batch(&refuse).unwrap();
}

/// The marks a run begun between the two commits writes are let go once the segments commit,
/// so the placing the delete owes is still owed when it is done.
#[test]
fn a_delete_owes_its_placing_again_once_the_segments_commit() {
    let w = World::new();
    let (gone, ()) = owing(&w, || ());
    gone.unwrap();
    assert_eq!(marks(&w), (None, None));
}

/// The second owe fails on the mark, as when another writer holds the hours past the wait:
/// today's copy is cut all the same, and the delete says it failed. The first owe passes, since
/// no mark is held then.
#[test]
fn a_delete_cuts_the_copies_though_owing_again_fails() {
    let w = World::new();
    let (gone, copy) = owing(&w, || {
        held(&w, "screen_placed_by");
        w.copy()
    });
    assert!(gone.is_err());
    assert_eq!(
        w.ends(),
        [Some(monday() + 5 * MIN), Some(monday() + 5 * MIN)]
    );
    assert_eq!(minutes(&copy), [(0, 5)]);
}

/// The second owe fails on the run token rather than on the mark: it lets go of neither, so the
/// mark stays as one change of the hours left it.
#[test]
fn a_delete_that_cannot_let_go_of_the_run_token_keeps_the_mark_too() {
    let w = World::new();
    let (gone, copy) = owing(&w, || {
        held(&w, "screen_placing");
        w.copy()
    });
    assert!(gone.is_err());
    assert_eq!(minutes(&copy), [(0, 5)]);
    assert_eq!(marks(&w).0.as_deref(), Some(MEANWHILE));
}

/// The segments' change does not commit, here on a deferred key it breaks: the second owe,
/// which follows that commit, does not run, so what the hours hold is as the first change left
/// it. The trigger is on an update, since this delete ends rows and removes none.
#[test]
fn a_delete_whose_segments_do_not_commit_owes_no_second_time() {
    let w = World::new();
    let (gone, ()) = owing(&w, || {
        w.screen().execute_batch(ORPHAN).unwrap();
    });
    assert!(gone.is_err());
    let meanwhile = (Some(MEANWHILE.to_string()), Some("1".to_string()));
    assert_eq!(marks(&w), meanwhile);
}

/// A full placing marked, then a delete that cannot read the turns and is stopped before its
/// segments commit: the placing it owes is still owed, so the time before its range is read.
#[test]
fn a_delete_stopped_before_its_segments_commit_still_owes_its_placing() {
    let w = World::new();
    w.closed(
        seg("test.notes", "Moonbeam", "", monday()),
        10,
        Signals::default(),
    );
    w.store.place_again(&forget_to(&w.hours), now()).unwrap();
    assert!(marks(&w).0.is_some());
    w.screen().execute_batch(ORPHAN).unwrap();
    let fail = |_| anyhow::bail!("the turns cannot be read");
    let failing = ToHours {
        signals: &fail,
        ..forget_to(&w.hours)
    };
    let gone = w
        .store
        .forget(monday() + 5 * MIN, monday() + 15 * MIN, &failing, now());
    assert!(gone.is_err());
    assert_eq!(marks(&w), (None, None));
}

/// A delete that reads the turns owes nothing, so the next run is not made to read all of it.
#[test]
fn a_delete_that_reads_the_turns_owes_nothing() {
    let w = World::new();
    w.closed(
        seg("test.notes", "Moonbeam", "", monday()),
        10,
        Signals::default(),
    );
    w.store.place_again(&forget_to(&w.hours), now()).unwrap();
    let before = marks(&w);
    assert!(before.0.is_some());
    let to = forget_to(&w.hours);
    w.store
        .forget(monday() + 5 * MIN, monday() + 15 * MIN, &to, now())
        .unwrap();
    assert_eq!(marks(&w), before);
}

/// A delete of the planned day whose own placing puts back a span an hour after now, keyed by
/// what `key` makes of the segments' ids, as a run's batch that read the segments before they
/// committed places one. A segment from 9 hours before now reaches into the range, so its
/// placing reads the turns; another, dated an hour after now by a clock run ahead, is taken, as
/// is one inside the range in the past. The ids of the three, and what the delete gave.
fn placed_meanwhile(
    w: &World,
    key: impl Fn([i64; 3]) -> String,
) -> ([i64; 3], anyhow::Result<usize>) {
    let noon = now() / 1000;
    let before = w.closed(
        seg("test.notes", "Moonbeam", "", noon - 9 * HOUR),
        120,
        Signals::default(),
    );
    let after = w.closed(
        seg("test.notes", "Moonbeam", "", noon + HOUR),
        10,
        Signals::default(),
    );
    let past = w.closed(
        seg("test.notes", "Moonbeam", "", noon - 6 * HOUR),
        10,
        Signals::default(),
    );
    let signals = |_| {
        w.hours
            .put_span(&ahead(format!("{}again", key([before, after, past]))))?;
        Ok(Signals::default())
    };
    let to = ToHours {
        signals: &signals,
        ..forget_to(&w.hours)
    };
    let gone = w
        .store
        .forget(noon - 8 * HOUR, noon + 16 * HOUR, &to, now());
    ([before, after, past], gone)
}

/// The span `placed_meanwhile` puts back, under `key`: 5 minutes from an hour after now.
fn ahead(key: String) -> Span {
    let at = now() + HOUR * 1000;
    Span {
        key,
        start_ms: at,
        end_ms: at + 5 * MIN * 1000,
        client_id: Some("c1".into()),
        project_id: None,
        out: false,
        app_type: AppType::Other,
        source: Source::Rules,
        rule: None,
        written_at_ms: now(),
    }
}

/// The span placed again of the row the delete took is taken out once more.
#[test]
fn a_delete_takes_again_what_is_still_to_come_placed_meanwhile() {
    let w = World::new();
    let (_, gone) = placed_meanwhile(&w, |[_, id, _]| format!("seg:screen:{id}:"));
    assert_eq!(gone.unwrap(), 2);
    let noon = now() / 1000;
    assert!(spans(&w).iter().all(|s| s.1 <= noon - 8 * HOUR));
}

/// A span still to come under the id the next segment gets, as a capture that closes one after
/// the delete began places, stays: the second cut is of the rows the delete took alone, and no
/// id of theirs is given again.
#[test]
fn a_delete_leaves_what_a_segment_it_did_not_take_placed_since() {
    let w = World::new();
    let (_, gone) = placed_meanwhile(&w, |[.., past]| format!("seg:screen:{}:", past + 1));
    gone.unwrap();
    assert_eq!(still_to_come(&w), [placed_ahead()]);
}

/// A row the delete ends or takes that ended by now has no time still to come, so it is not cut
/// again: a delete of the past only waits for the hours when it owes them.
#[test]
fn a_delete_cuts_no_row_again_that_ended_by_now() {
    for row in [0, 2] {
        let w = World::new();
        let (_, gone) = placed_meanwhile(&w, |ids| format!("seg:screen:{}:", ids[row]));
        gone.unwrap();
        assert_eq!(still_to_come(&w), [placed_ahead()], "row {row}");
    }
}

/// The span `placed_meanwhile` puts back, as `spans` reads it.
fn placed_ahead() -> (i64, i64, Option<String>) {
    let ahead = now() / 1000 + HOUR;
    (ahead, ahead + 5 * MIN, Some("c1".into()))
}

/// The spans of the record that start after now.
fn still_to_come(w: &World) -> Vec<(i64, i64, Option<String>)> {
    spans(w)
        .into_iter()
        .filter(|s| s.0 > now() / 1000)
        .collect()
}

/// The second cut is refused, as when another writer holds the hours past the wait: the delete
/// says it failed, with its segments done.
#[test]
fn a_delete_says_it_failed_when_what_is_still_to_come_cannot_be_cut_again() {
    let w = World::new();
    let refuse =
        "CREATE TRIGGER held BEFORE DELETE ON hour_spans WHEN OLD.key = 'seg:screen:2:again'
         BEGIN SELECT RAISE(ABORT, 'the hours are held'); END;";
    let record = Connection::open(w.dirs.data.join(files::BRAIN)).unwrap();
    record.execute_batch(refuse).unwrap();
    let ([before, after, _], gone) = placed_meanwhile(&w, |[_, id, _]| format!("seg:screen:{id}:"));
    assert_eq!(after, 2, "the trigger names the row taken");
    assert!(gone.is_err());
    assert_eq!(w.ends(), [Some(now() / 1000 - 8 * HOUR)]);
    assert_eq!(before, 1);
}

/// A copy held by another writer, and a delete that owes a placing: owing again is not skipped
/// for it, so a run begun between the two commits keeps no mark.
#[test]
fn a_delete_owes_its_placing_again_though_a_copy_cannot_be_cut() {
    let w = World::new();
    let (gone, _holder) = owing(&w, || {
        let holder = Connection::open(w.copy()).unwrap();
        holder.execute_batch("BEGIN EXCLUSIVE").unwrap();
        holder
    });
    assert!(gone.is_err());
    assert_eq!(marks(&w), (None, None));
}

/// A delete of time still to come keeps what a row had before it: the second cut is of the range
/// only, so the blocks of a taken row before it stay.
#[test]
fn a_delete_of_a_range_to_come_keeps_a_rows_time_before_it() {
    let w = World::new();
    let noon = now() / 1000;
    w.closed(
        seg("test.notes", "Moonbeam", "", noon + 10 * MIN),
        60,
        Signals::default(),
    );
    let to = forget_to(&w.hours);
    w.store
        .forget(noon + 30 * MIN, noon + 40 * MIN, &to, now())
        .unwrap();
    let before: Vec<_> = spans(&w)
        .into_iter()
        .filter(|s| s.0 < noon + 30 * MIN)
        .collect();
    assert_eq!(before.first().map(|s| s.0), Some(noon + 10 * MIN));
    assert_eq!(
        before
            .iter()
            .map(|s| s.1.min(noon + 30 * MIN) - s.0)
            .sum::<i64>(),
        20 * MIN
    );
    assert!(
        spans(&w)
            .iter()
            .all(|s| s.1 <= noon + 30 * MIN || s.0 >= noon + 40 * MIN)
    );
}

/// A reviewed week keeps what the person said was right through the second cut as through the
/// first.
#[test]
fn a_delete_cuts_nothing_again_in_a_reviewed_week() {
    let w = World::new();
    let noon = now() / 1000;
    w.closed(
        seg("test.notes", "Moonbeam", "", noon + HOUR),
        10,
        Signals::default(),
    );
    w.hours
        .lock_week((monday() + 28 * 86_400) * 1000, now())
        .unwrap();
    let before = spans(&w);
    assert!(!before.is_empty());
    let to = forget_to(&w.hours);
    w.store
        .forget(noon - 8 * HOUR, noon + 16 * HOUR, &to, now())
        .unwrap();
    assert_eq!(spans(&w), before);
}

/// A row moved in, dated an hour after now, taken by the delete: what a batch placed of it
/// meanwhile is under the key the bridge gave it, and goes as well.
#[test]
fn a_delete_takes_again_what_a_moved_row_placed_meanwhile() {
    let w = World::new();
    let noon = now() / 1000;
    let none = |_| Ok(Signals::default());
    let row = seg("test.notes", "Moonbeam", "", noon + HOUR);
    let moved = w.to(&none);
    w.store
        .move_in(
            &older(1, "ahead"),
            &row,
            noon + HOUR + 10 * MIN,
            &moved,
            now(),
        )
        .unwrap();
    w.closed(
        seg("test.notes", "Moonbeam", "", noon - 9 * HOUR),
        120,
        Signals::default(),
    );
    let signals = |_| {
        w.hours.put_span(&ahead("seg:old:ahead:again".into()))?;
        Ok(Signals::default())
    };
    let to = ToHours {
        signals: &signals,
        ..forget_to(&w.hours)
    };
    let gone = w
        .store
        .forget(noon - 8 * HOUR, noon + 16 * HOUR, &to, now());
    assert_eq!(gone.unwrap(), 1);
    assert_eq!(still_to_come(&w), []);
}

/// A segment written after a delete took the last one does not take its id, so the spans the
/// delete takes again by that id are never the new segment's.
#[test]
fn a_segment_written_after_a_delete_takes_a_new_id() {
    let w = World::new();
    let first = w.closed(
        seg("test.notes", "Moonbeam", "", monday()),
        10,
        Signals::default(),
    );
    let to = forget_to(&w.hours);
    w.store
        .forget(monday(), monday() + 10 * MIN, &to, now())
        .unwrap();
    let next = w.closed(
        seg("test.notes", "Moonbeam", "", monday() + HOUR),
        10,
        Signals::default(),
    );
    assert!(next > first);
}

/// Brain's own row from 9 hours before now to 70 minutes after it, as a clock set back leaves,
/// ended by the delete at its start: what a batch between the two commits placed of its time to
/// come goes as well.
#[test]
fn a_delete_takes_again_what_a_row_it_ended_placed_meanwhile() {
    let w = World::new();
    let noon = now() / 1000;
    let id = w.closed(
        seg("test.notes", "Moonbeam", "", noon - 9 * HOUR),
        610,
        Signals::default(),
    );
    let signals = |_| {
        w.hours.put_span(&ahead(format!("seg:screen:{id}:again")))?;
        Ok(Signals::default())
    };
    let to = ToHours {
        signals: &signals,
        ..forget_to(&w.hours)
    };
    let gone = w
        .store
        .forget(noon - 8 * HOUR, noon + 16 * HOUR, &to, now());
    assert_eq!(gone.unwrap(), 0);
    assert_eq!(w.ends(), [Some(noon - 8 * HOUR)]);
    assert_eq!(still_to_come(&w), []);
}

/// A copy that cannot be cut and a second owe that fails: the delete tells of both, so its
/// caller knows running it again leaves the placing unowed.
#[test]
fn a_delete_tells_every_failure_after_its_segments_commit() {
    let w = World::new();
    let (gone, _holder) = owing(&w, || {
        held(&w, "screen_placed_by");
        let holder = Connection::open(w.copy()).unwrap();
        holder.execute_batch("BEGIN EXCLUSIVE").unwrap();
        holder
    });
    let told = format!("{:#}", gone.unwrap_err());
    assert!(told.contains("the hours are held"), "{told}");
    assert!(told.contains("; and "), "{told}");
}

/// Today's copy is held until the record has been cut again, which a trigger in the record tells
/// by a setting: the delete cuts the record again before the copies, so the copy is let go by
/// the time it is cut and the delete goes through.
#[test]
fn a_delete_cuts_the_record_again_before_the_copies() {
    let w = World::new();
    let noon = now() / 1000;
    let id = w.closed(
        seg("test.notes", "Moonbeam", "", noon - 9 * HOUR),
        610,
        Signals::default(),
    );
    let holder = Connection::open(w.copy()).unwrap();
    holder.execute_batch("BEGIN EXCLUSIVE").unwrap();
    let record = w.dirs.data.join(files::BRAIN);
    let told = format!(
        "CREATE TRIGGER cut_again AFTER DELETE ON hour_spans
         WHEN OLD.key = 'seg:screen:{id}:again'
         BEGIN INSERT INTO settings(key, value) VALUES ('test_cut_again', '1'); END;"
    );
    Connection::open(&record)
        .unwrap()
        .execute_batch(&told)
        .unwrap();
    let watched = record.clone();
    let letting_go = std::thread::spawn(move || {
        let conn = Connection::open(watched).unwrap();
        let seen = "SELECT EXISTS(SELECT 1 FROM settings WHERE key = 'test_cut_again')";
        // A bound only so a broken delete cannot hold the test for ever.
        for _ in 0..6_000 {
            if conn.query_row(seen, [], |r| r.get::<_, bool>(0)).unwrap() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        holder.execute_batch("ROLLBACK").unwrap();
    });
    let signals = |_| {
        w.hours.put_span(&ahead(format!("seg:screen:{id}:again")))?;
        Ok(Signals::default())
    };
    let to = ToHours {
        signals: &signals,
        ..forget_to(&w.hours)
    };
    let gone = w
        .store
        .forget(noon - 8 * HOUR, noon + 16 * HOUR, &to, now());
    letting_go.join().unwrap();
    assert_eq!(gone.unwrap(), 0);
}
