//! A no is lifted only by the daemon, on a yes in its window, and never on what a request says.

use std::fs;

use brain_platform::clock::{Clock, SystemClock};
use rusqlite::Connection;
use serde_json::{Value, json};

use crate::Home;
use crate::daemon::{Daemon, until};
use crate::share::{asking, held_window, leave, requests, shown, two, window};

const NAME: &str = "Ana Example";

fn people(h: &Home, command: &str, stdin: &str) -> i32 {
    h.brain()
        .args(["people", command])
        .write_stdin(stdin)
        .output()
        .unwrap()
        .status
        .code()
        .unwrap()
}

fn may_record(h: &Home) -> i32 {
    people(
        h,
        "may-record",
        &json!({"scope": "record", "who": [{"names": [NAME]}]}).to_string(),
    )
}

/// Ana declines in a room, as a recorder tells brain.
fn declined(h: &Home, room: &str) {
    let told =
        json!({"scope": "record", "source": "meet", "evidence": room, "who": [{"names": [NAME]}]});
    assert_eq!(people(h, "note-decline", &told.to_string()), 0);
}

/// The person and the newest row of their facts, as a tool reads them.
fn held(h: &Home) -> (String, i64) {
    Connection::open(h.store_db())
        .unwrap()
        .query_row(
            "SELECT person, max(rowid) FROM person_facts GROUP BY person",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
}

fn note_id(h: &Home) -> String {
    let index = brain_index::Index::open(&h.home.path().join("data")).unwrap();
    index.lookup("work/a.md").unwrap().unwrap().note.to_string()
}

fn leave_lift(h: &Home, request: &Value) {
    fs::create_dir_all(requests(h)).unwrap();
    let tmp = requests(h).join("tmp");
    fs::write(&tmp, request.to_string()).unwrap();
    fs::rename(tmp, requests(h).join("lift.json")).unwrap();
}

fn asked(h: &Home, at: jiff::Timestamp) -> Value {
    let (person, newest) = held(h);
    json!({"people": [{"person": person, "newest": newest}], "note": note_id(h), "scope": "record", "at": at})
}

fn result(h: &Home) -> String {
    brain_index::store::Store::open(&h.home.path().join("data"))
        .ok()
        .and_then(|s| s.meta("lift.result").unwrap())
        .unwrap_or_default()
}

fn wait_result(h: &Home, d: &Daemon, outcome: &str) {
    until(
        &format!("a lift answered {outcome}"),
        || result(h).starts_with(outcome),
        || d.stderr(),
    );
}

/// A home with Ana's no standing, and a daemon whose window answers by `stub`.
fn declined_home(stub: impl Fn(&Home) -> String) -> (Home, Daemon) {
    let h = two();
    declined(&h, "room-one");
    assert_eq!(may_record(&h), 1);
    let stub = stub(&h);
    let d = asking(&h, &stub, &[]);
    (h, d)
}

#[test]
fn a_yes_lifts_and_a_no_does_not() {
    let (h, d) = declined_home(|h| window(h, "exit 0"));
    leave_lift(&h, &asked(&h, SystemClock.now()));
    wait_result(&h, &d, "yes");
    assert_eq!(may_record(&h), 0);

    let (h, d) = declined_home(|h| window(h, "exit 1"));
    leave_lift(&h, &asked(&h, SystemClock.now()));
    wait_result(&h, &d, "no");
    assert_eq!(may_record(&h), 1);
}

#[test]
fn the_name_reaches_the_window_on_stdin_and_never_in_argv() {
    let (h, d) = declined_home(|h| {
        let then = format!("cat > '{}'; exit 0", h.home.path().join("stdin").display());
        window(h, &then)
    });
    leave_lift(&h, &asked(&h, SystemClock.now()));
    wait_result(&h, &d, "yes");
    let stdin = fs::read_to_string(h.home.path().join("stdin")).unwrap();
    assert!(stdin.contains(NAME), "{stdin}");
    assert!(!shown(&h).join("\n").contains(NAME));
}

#[test]
fn a_no_answer_lifts_nothing() {
    let (h, d) = declined_home(|h| window(h, "echo boom >&2; exit 2"));
    leave_lift(&h, &asked(&h, SystemClock.now()));
    wait_result(&h, &d, "failed:");
    assert_eq!(may_record(&h), 1);
}

#[test]
fn a_decline_from_a_newer_fact_at_the_yes_lifts_nothing() {
    let (h, d) = declined_home(held_window_stub);
    let gate = h.home.path().join("answer");
    leave_lift(&h, &asked(&h, SystemClock.now()));
    until("the window", || !shown(&h).is_empty(), || d.stderr());
    declined(&h, "room-two");
    fs::write(gate, "").unwrap();
    wait_result(&h, &d, "no: something newer");
    assert_eq!(may_record(&h), 1);
}

fn held_window_stub(h: &Home) -> String {
    held_window(h).1
}

#[test]
fn a_share_and_a_lift_are_never_asked_at_once() {
    let (h, d) = declined_home(held_window_stub);
    let gate = h.home.path().join("answer");
    leave(&h, "work", SystemClock.now());
    leave_lift(&h, &asked(&h, SystemClock.now()));
    until("the first window", || !shown(&h).is_empty(), || d.stderr());
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert_eq!(shown(&h).len(), 1, "{:?}", shown(&h));
    fs::write(gate, "").unwrap();
    until("the second window", || shown(&h).len() == 2, || d.stderr());
}

#[test]
fn a_request_from_the_future_or_too_old_opens_no_window() {
    for at in [
        SystemClock.now() + jiff::SignedDuration::from_mins(5),
        SystemClock.now() - jiff::SignedDuration::from_mins(30),
    ] {
        let (h, d) = declined_home(|h| window(h, "exit 0"));
        leave_lift(&h, &asked(&h, at));
        wait_result(&h, &d, "failed:");
        assert!(shown(&h).is_empty());
        assert_eq!(may_record(&h), 1);
    }
}

#[test]
fn a_request_brain_cannot_trust_opens_no_window() {
    type Spoil = Box<dyn Fn(&mut Value)>;
    let cases: [(&str, Spoil); 4] = [
        (
            "a note it does not hold",
            Box::new(|r| r["note"] = json!("0197c3a8-7b52-7000-8000-00000000dead")),
        ),
        ("an unknown scope", Box::new(|r| r["scope"] = json!("sing"))),
        (
            "an unknown person",
            Box::new(|r| r["people"][0]["person"] = json!("nobody")),
        ),
        ("an unknown field", Box::new(|r| r["name"] = json!(NAME))),
    ];
    for (what, spoil) in cases {
        let (h, d) = declined_home(|h| window(h, "exit 0"));
        let mut request = asked(&h, SystemClock.now());
        spoil(&mut request);
        leave_lift(&h, &request);
        wait_result(&h, &d, "failed:");
        assert!(shown(&h).is_empty(), "{what}");
        assert_eq!(may_record(&h), 1, "{what}");
    }
}
