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
    may_record_of(h, NAME)
}

fn may_record_of(h: &Home, name: &str) -> i32 {
    people(
        h,
        "may-record",
        &json!({"scope": "record", "who": [{"names": [name]}]}).to_string(),
    )
}

/// Ana declines in a room, as a recorder tells brain.
fn declined(h: &Home, room: &str) {
    declined_by(h, NAME, room);
}

fn declined_by(h: &Home, name: &str, room: &str) {
    let told =
        json!({"scope": "record", "source": "meet", "evidence": room, "who": [{"names": [name]}]});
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

/// Each person going by `name`, with the newest row of their facts.
fn held_by(h: &Home, name: &str) -> Vec<(String, i64)> {
    let folded = brain_index::people::Name::new(name).unwrap();
    let c = Connection::open(h.store_db()).unwrap();
    let mut q = c
        .prepare(
            "SELECT p.person, max(f.rowid) FROM person_names p
             JOIN person_facts f ON f.person = p.person WHERE p.folded = ?1 GROUP BY p.person",
        )
        .unwrap();
    q.query_map([folded.folded()], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// A second person going by `name`, who also said no.
fn second_of(h: &Home, name: &str) -> String {
    let folded = brain_index::people::Name::new(name).unwrap();
    let id = "0197c3a8-7b52-7000-8000-000000000002";
    let c = Connection::open(h.store_db()).unwrap();
    c.execute(
        "INSERT INTO people(id, display_name, kind, made_by, created_at)
         VALUES (?1, ?2, 'person', 'source', '2026-12-01T00:00:00Z')",
        [id, name],
    )
    .unwrap();
    c.execute(
        "INSERT INTO person_names(id, person, name, folded, origin) VALUES (?1, ?2, ?3, ?4, 'source')",
        [&format!("{id}:n"), id, name, folded.folded()],
    )
    .unwrap();
    c.execute(
        "INSERT INTO person_facts(id, person, scope, source, state, at, evidence_key)
         VALUES ('0197c3a8-7b52-7000-8000-000000000003', ?1, 'record', 'meet', 'declined', '2026-12-01T00:00:00Z', 'room-two')",
        [id],
    )
    .unwrap();
    id.to_string()
}

fn note_id(h: &Home) -> String {
    note_of(h, "work/a.md")
}

fn note_of(h: &Home, path: &str) -> String {
    let index = brain_index::Index::open(&h.home.path().join("data")).unwrap();
    index.lookup(path).unwrap().unwrap().note.to_string()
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
    declined_home_with(&[], stub)
}

/// The same, over notes `extra` written and indexed first.
fn declined_home_with(extra: &[(&str, &str)], stub: impl Fn(&Home) -> String) -> (Home, Daemon) {
    let h = two();
    for (path, text) in extra {
        h.put(path, text);
        if !path.contains("fresh") {
            crate::share::aged(&h, path);
        }
    }
    h.run(&["index"]);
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

/// The grant and what came of it are one commit: a stop after the grant is never told as a window
/// left unanswered.
#[test]
fn a_stop_after_the_grant_is_told_as_lifted() {
    let h = two();
    declined(&h, "room-one");
    let gate = h.home.path().join("granted-gate");
    fs::write(&gate, "").unwrap();
    let waiting = gate.with_extension("waiting");
    let stub = window(&h, "exit 0");
    let d = asking(
        &h,
        &stub,
        &[("BRAIN_TEST_LIFT_GRANTED_GATE", gate.to_str().unwrap())],
    );
    leave_lift(&h, &asked(&h, SystemClock.now()));
    until("the held grant", || waiting.exists(), || d.stderr());
    drop(d);
    assert_eq!(may_record(&h), 0);
    let d = asking(&h, &stub, &[]);
    d.wait_for_passes(1);
    assert!(!d.stderr().contains("left unanswered"), "{}", d.stderr());
    assert!(result(&h).starts_with("yes"), "{}", result(&h));
}

/// The lift window is the one dialog every window opens through: a stand-in is given its title,
/// text and button as `ask` gives them, while osascript reads them from a file.
#[test]
fn the_lift_window_is_asked_like_every_other() {
    let (h, d) = declined_home(|h| window(h, "exit 0"));
    leave_lift(&h, &asked(&h, SystemClock.now()));
    wait_result(&h, &d, "yes");
    let shown = shown(&h);
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert!(shown[0].starts_with("run|Lift this no?|"), "{shown:?}");
    assert!(shown[0].contains(NAME), "{shown:?}");
    assert!(shown[0].ends_with("|Lift it"), "{shown:?}");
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

/// The same no said again in the same room while the window is open is a newer word: the yes
/// lifts nothing.
#[test]
fn a_repeated_no_while_the_window_is_open_lifts_nothing() {
    let (h, d) = declined_home(held_window_stub);
    let gate = h.home.path().join("answer");
    leave_lift(&h, &asked(&h, SystemClock.now()));
    until("the window", || !shown(&h).is_empty(), || d.stderr());
    declined(&h, "room-one");
    fs::write(gate, "").unwrap();
    wait_result(&h, &d, "no: something newer");
    assert_eq!(may_record(&h), 1);
}

/// A request waiting behind another window counts as a window open: the same no said again then
/// is a newer word too.
#[test]
fn a_repeated_no_while_the_lift_waits_lifts_nothing() {
    use crate::clients::window::{held, name_a_capture};

    let h = two();
    declined(&h, "room-one");
    name_a_capture(&h);
    let (stub, release) = held(&h, 0);
    let opened = || {
        fs::read_to_string(h.home.path().join("shown"))
            .unwrap_or_default()
            .matches("\n---\n")
            .count()
    };
    let d = asking(&h, &stub, &[("BRAIN_TEST_FOLLOW_EVERY_MS", "100")]);
    until("the hours window", || opened() == 1, || d.stderr());
    leave_lift(&h, &asked(&h, SystemClock.now()));
    declined(&h, "room-one");
    fs::write(&release, "").unwrap();
    until("the lift window", || opened() == 2, || d.stderr());
    fs::write(&release, "").unwrap();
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

/// Hours' window is one window too: a lift left while it is open waits for its answer.
#[test]
fn a_lift_waits_for_the_hours_window() {
    use crate::clients::window::{held, name_a_capture};

    let h = two();
    declined(&h, "room-one");
    name_a_capture(&h);
    let (stub, release) = held(&h, 1);
    // Each window the stand-in opened, whatever its words.
    let opened = || {
        fs::read_to_string(h.home.path().join("shown"))
            .unwrap_or_default()
            .matches("\n---\n")
            .count()
    };
    let d = asking(&h, &stub, &[("BRAIN_TEST_FOLLOW_EVERY_MS", "100")]);
    until("the hours window", || opened() == 1, || d.stderr());
    leave_lift(&h, &asked(&h, SystemClock.now()));
    std::thread::sleep(std::time::Duration::from_secs(2));
    assert_eq!(opened(), 1, "{}", d.stderr());
    assert!(!h.home.path().join("overlap").exists());
    fs::write(&release, "").unwrap();
    until("the lift window", || opened() == 2, || d.stderr());
    fs::write(&release, "").unwrap();
    wait_result(&h, &d, "no");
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

#[test]
fn a_request_naming_a_second_person_opens_no_window() {
    let (h, d) = declined_home(|h| window(h, "exit 0"));
    declined_by(&h, "Bob Other", "room-one");
    let ana = held_by(&h, NAME)[0].clone();
    let bob = held_by(&h, "Bob Other")[0].clone();
    let request = json!({
        "people": [{"person": ana.0, "newest": ana.1}, {"person": bob.0, "newest": bob.1}],
        "note": note_id(&h), "scope": "record", "at": SystemClock.now()
    });
    leave_lift(&h, &request);
    wait_result(&h, &d, "failed:");
    assert!(shown(&h).is_empty());
    assert_eq!(may_record(&h), 1);
    assert_eq!(may_record_of(&h, "Bob Other"), 1);
}

#[test]
fn a_request_missing_a_person_of_the_name_opens_no_window() {
    let (h, d) = declined_home(|h| window(h, "exit 0"));
    second_of(&h, NAME);
    // Only one of the two Anas is named.
    let ana = held_by(&h, NAME)[0].clone();
    let request = json!({
        "people": [{"person": ana.0, "newest": ana.1}],
        "note": note_id(&h), "scope": "record", "at": SystemClock.now()
    });
    leave_lift(&h, &request);
    wait_result(&h, &d, "failed:");
    assert!(shown(&h).is_empty());
    assert_eq!(may_record(&h), 1);
}

#[test]
fn one_yes_lifts_every_person_of_the_name() {
    let (h, d) = declined_home(|h| window(h, "exit 0"));
    second_of(&h, NAME);
    let both = held_by(&h, NAME);
    assert_eq!(both.len(), 2);
    let people: Vec<Value> = both
        .iter()
        .map(|(person, newest)| json!({"person": person, "newest": newest}))
        .collect();
    let request = json!({
        "people": people, "note": note_id(&h), "scope": "record", "at": SystemClock.now()
    });
    leave_lift(&h, &request);
    wait_result(&h, &d, "yes");
    assert_eq!(may_record(&h), 0);
    let grants: i64 = Connection::open(h.store_db())
        .unwrap()
        .query_row(
            "SELECT count(*) FROM person_facts WHERE source = 'told' AND state = 'granted'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(grants, 2);
}

#[test]
fn a_note_that_is_not_their_word_opens_no_window() {
    let extra = [
        ("rooms/squads/post.md", "Ana Example said it is fine now.\n"),
        ("working-memory/m.md", "Ana Example said it is fine now.\n"),
        ("work/fresh.md", "Ana Example said it is fine now.\n"),
    ];
    for (path, _) in extra {
        let (h, d) = declined_home_with(&extra, |h| window(h, "exit 0"));
        let (person, newest) = held(&h);
        let request = json!({
            "people": [{"person": person, "newest": newest}],
            "note": note_of(&h, path), "scope": "record", "at": SystemClock.now()
        });
        leave_lift(&h, &request);
        wait_result(&h, &d, "failed:");
        assert!(shown(&h).is_empty(), "{path}");
        assert_eq!(may_record(&h), 1, "{path}");
    }
}

#[test]
fn a_lift_is_not_dated_before_what_is_held() {
    let (h, d) = declined_home(|h| window(h, "exit 0"));
    // A no dated far ahead of the clock.
    Connection::open(h.store_db())
        .unwrap()
        .execute("UPDATE person_facts SET at = '2030-01-01T00:00:00Z'", [])
        .unwrap();
    leave_lift(&h, &asked(&h, SystemClock.now()));
    wait_result(&h, &d, "yes");
    let at: String = Connection::open(h.store_db())
        .unwrap()
        .query_row(
            "SELECT at FROM person_facts WHERE state = 'granted'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(at, "2030-01-01T00:00:01Z");
    assert_eq!(may_record(&h), 0);
}

#[test]
fn a_meet_yes_writes_nothing() {
    let (h, _d) = declined_home(|h| window(h, "exit 0"));
    // The recorder's door takes a question and a no; whatever a yes might be called, it is refused.
    for command in [
        "grant",
        "note-grant",
        "note-yes",
        "lift",
        "yes",
        "note-lift",
    ] {
        let out = people(
            &h,
            command,
            "{\"scope\": \"record\", \"who\": [{\"names\": [\"Ana Example\"]}]}",
        );
        assert_ne!(out, 0, "{command}");
    }
    assert_eq!(may_record(&h), 1);
}
