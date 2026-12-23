//! A full placing again runs in batches, so the switch is never kept waiting by it, and it marks
//! what it placed by only if hours stayed on throughout. Every client and title here is made up.

use std::cell::{Cell, RefCell};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use brain_hours::{Hours, Signals, Switch};
use brain_index::files;
use brain_screen::ToHours;
use rusqlite::Connection;

use crate::hours::{MIN, World, forget_to, monday, now, tz};

/// What placing again marks once it has placed everything by the directory of now.
fn marked(w: &World) -> Option<String> {
    w.hours.setting("screen_placed_by").unwrap()
}

/// Places every closed segment again while another process, on its first reading, does `then`
/// with hours of its own. What `then` answered.
fn placing_while(w: &World, then: fn(&Hours) -> anyhow::Result<()>) -> anyhow::Result<()> {
    let other = RefCell::new(Some(Hours::open_in(&w.dirs.data, tz()).unwrap()));
    let doing: RefCell<Option<JoinHandle<anyhow::Result<()>>>> = RefCell::new(None);
    let signals = |_| {
        if let Some(hours) = other.borrow_mut().take() {
            *doing.borrow_mut() = Some(thread::spawn(move || then(&hours)));
        }
        Ok(Signals::default())
    };
    let to = ToHours {
        signals: &signals,
        ..forget_to(&w.hours)
    };
    w.store.place_again(&to, now()).unwrap();
    let other_process = doing.borrow_mut().take().unwrap();
    other_process.join().unwrap()
}

#[test]
fn a_switch_off_is_not_kept_waiting_by_a_full_placing() {
    let w = World::new();
    w.many(250);
    let answered = placing_while(&w, |hours| hours.set_switch(Switch::Off));
    assert!(answered.is_ok(), "{answered:?}");
    assert!(!w.hours.is_on().unwrap());
    assert_eq!(marked(&w), None);
}

#[test]
fn hours_off_and_on_during_a_placing_keep_no_mark() {
    let w = World::new();
    w.many(1000);
    let answered = placing_while(&w, |hours| {
        hours.set_switch(Switch::Off)?;
        thread::sleep(Duration::from_millis(400));
        hours.set_switch(Switch::On)
    });
    assert!(answered.is_ok(), "{answered:?}");
    assert!(w.hours.is_on().unwrap());
    assert_eq!(marked(&w), None);
}

#[test]
fn a_placing_hours_stay_on_through_is_marked() {
    let w = World::new();
    w.many(250);
    w.store.place_again(&forget_to(&w.hours), now()).unwrap();
    assert!(marked(&w).is_some());
}

/// While the second segment of a batch is read, the first one's span is not yet in the store for
/// any other reader: the batch is one change, kept whole or not at all.
#[test]
fn a_batch_is_one_change() {
    let w = World::new();
    w.many(2);
    let calls = Cell::new(0);
    let seen = Cell::new(None);
    let signals = |_| {
        calls.set(calls.get() + 1);
        if calls.get() == 2 {
            let other = Connection::open(w.dirs.data.join(files::BRAIN)).unwrap();
            let first = "SELECT count(*) FROM hour_spans WHERE start_ms = ?1";
            let held: i64 = other
                .query_row(first, [monday() * 1000], |r| r.get(0))
                .unwrap();
            seen.set(Some(held));
        }
        Ok(Signals::default())
    };
    let to = ToHours {
        signals: &signals,
        ..forget_to(&w.hours)
    };
    w.store.place_again(&to, now()).unwrap();
    assert_eq!(seen.get(), Some(0));
    assert_eq!(w.spans().len(), 2);
}

/// A full placing owed to a change of the terminals is cut short; the change is taken back
/// before the next. Every segment is still owed, the oldest included.
#[test]
fn an_interrupted_full_placing_is_still_owed() {
    let w = World::new();
    w.many(150);
    let unnamed: [String; 0] = [];
    w.store.place_again(&forget_to(&w.hours), now()).unwrap();
    let named = ["test.notes".to_string()];
    let calls = Cell::new(0);
    let cut_short = |_| {
        calls.set(calls.get() + 1);
        anyhow::ensure!(calls.get() <= 100, "the computer slept");
        Ok(Signals::default())
    };
    let to = ToHours {
        hours: &w.hours,
        terminals: &named,
        signals: &cut_short,
    };
    assert!(w.store.place_again(&to, now() + 3_600_000).is_err());

    let oldest = Cell::new(i64::MAX);
    let reading = |at: i64| {
        oldest.set(oldest.get().min(at));
        Ok(Signals::default())
    };
    let to = ToHours {
        hours: &w.hours,
        terminals: &unnamed,
        signals: &reading,
    };
    w.store.place_again(&to, now() + 7_200_000).unwrap();
    assert_eq!(oldest.get(), (monday() + MIN) * 1000);
}

/// Hours go off as the last batch's segments are deleted: that batch places nothing, so only
/// asking the switch at its end keeps the mark from being written while hours are off.
#[test]
fn a_last_batch_all_gone_keeps_no_mark_once_off() {
    let w = World::new();
    w.many(101);
    let calls = Cell::new(0);
    let signals = |_| {
        calls.set(calls.get() + 1);
        if calls.get() == 100 {
            w.drop_segment(101);
            w.hours.set_switch(Switch::Off)?;
        }
        Ok(Signals::default())
    };
    let to = ToHours {
        signals: &signals,
        ..forget_to(&w.hours)
    };
    w.store.place_again(&to, now()).unwrap();
    assert_eq!(marked(&w), None);
}

/// A delete between batches of a full placing whose own placing cannot read the turns: the
/// placing it owes is not marked done by the run already under way.
#[test]
fn a_delete_that_owes_a_placing_unmarks_one_under_way() {
    let w = World::new();
    w.many(101);
    let fail = |_| anyhow::bail!("the turns cannot be read");
    let failing = ToHours {
        signals: &fail,
        ..forget_to(&w.hours)
    };
    let calls = Cell::new(0);
    let signals = |_| {
        calls.set(calls.get() + 1);
        if calls.get() == 100 {
            let last = monday() + 200 * MIN;
            w.store.forget(last + 30, last + MIN, &failing, now())?;
        }
        Ok(Signals::default())
    };
    let to = ToHours {
        signals: &signals,
        ..forget_to(&w.hours)
    };
    w.store.place_again(&to, now()).unwrap();
    assert_eq!(marked(&w), None);
}
