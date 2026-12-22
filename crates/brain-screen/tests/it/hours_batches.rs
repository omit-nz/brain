//! A full placing again runs in batches, so the switch is never kept waiting by it, and it marks
//! what it placed by only if hours stayed on throughout. Every client and title here is made up.

use std::cell::RefCell;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use brain_hours::{Hours, Signals, Switch};
use brain_screen::ToHours;

use crate::hours::{World, forget_to, now, tz};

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
