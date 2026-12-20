use std::time::Duration;

use brain_index::db::{self, Durability};
use brain_index::files;
use brain_index::people::{
    Lifted, Name, Scope, Source, Verdict, lift, may_record, note_decline, standing, tell_decline,
};
use brain_index::store::{MIGRATIONS, Store};
use jiff::Timestamp;
use rusqlite::Connection;

const NOON: &str = "2026-11-02T12:00:00Z";
const NOTE: &str = "0197c3a8-7b52-7000-8000-000000000001";

fn store(data: &tempfile::TempDir) -> Store {
    drop(
        db::open(
            &data.path().join(files::BRAIN),
            MIGRATIONS,
            Durability::Full,
        )
        .unwrap(),
    );
    std::fs::write(data.path().join(files::BRAIN_MADE), "").unwrap();
    Store::open_current(data.path(), Duration::from_secs(5)).unwrap()
}

fn sql(data: &tempfile::TempDir) -> Connection {
    Connection::open(data.path().join(files::BRAIN)).unwrap()
}

fn ana() -> Name {
    Name::new("Ana Example").unwrap()
}

fn at(text: &str) -> Timestamp {
    text.parse().unwrap()
}

fn verdict(store: &Store, scope: Scope) -> Verdict {
    may_record(store, &[ana()], scope)
}

/// A no of `source` and `scope` on the people named Ana, as that source would write it.
fn no(store: &Store, scope: Scope, source: Source, when: &str) {
    note_decline(store, &[ana()], scope, source, "room", at(when)).unwrap();
}

#[test]
fn a_lift_writes_a_told_grant_and_the_check_allows() {
    let data = tempfile::tempdir().unwrap();
    let store = store(&data);
    no(&store, Scope::Record, Source::Meet, NOON);
    let held = standing(&store, &ana(), Scope::Record).unwrap();
    assert_eq!(verdict(&store, Scope::Record), Verdict::Declined);
    let done = lift(
        &store,
        &held,
        Scope::Record,
        NOTE,
        at("2026-11-03T12:00:00Z"),
        &[],
    )
    .unwrap();
    assert_eq!(done, Lifted::Granted);
    assert_eq!(verdict(&store, Scope::Record), Verdict::Allow);
}

#[test]
fn a_newer_fact_refuses_the_lift() {
    let data = tempfile::tempdir().unwrap();
    let store = store(&data);
    no(&store, Scope::Record, Source::Meet, NOON);
    let held = standing(&store, &ana(), Scope::Record).unwrap();
    // Another no lands after the person was asked.
    no(
        &store,
        Scope::Record,
        Source::Whatsapp,
        "2026-11-02T12:00:05Z",
    );
    let done = lift(
        &store,
        &held,
        Scope::Record,
        NOTE,
        at("2026-11-03T12:00:00Z"),
        &[],
    )
    .unwrap();
    assert_eq!(done, Lifted::Newer);
    assert_eq!(verdict(&store, Scope::Record), Verdict::Declined);
    let grants: i64 = sql(&data)
        .query_row(
            "SELECT count(*) FROM person_facts WHERE state = 'granted'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(grants, 0);
}

#[test]
fn a_lift_for_one_scope_leaves_the_other() {
    let data = tempfile::tempdir().unwrap();
    let store = store(&data);
    no(&store, Scope::Record, Source::Meet, NOON);
    no(&store, Scope::Ai, Source::Crm, NOON);
    let held = standing(&store, &ana(), Scope::Record).unwrap();
    lift(
        &store,
        &held,
        Scope::Record,
        NOTE,
        at("2026-11-03T12:00:00Z"),
        &[],
    )
    .unwrap();
    assert_eq!(verdict(&store, Scope::Record), Verdict::Allow);
    assert_eq!(verdict(&store, Scope::Ai), Verdict::Declined);
}

#[test]
fn a_meet_grant_does_not_lift_a_told_no() {
    let data = tempfile::tempdir().unwrap();
    let store = store(&data);
    tell_decline(&store, &[ana()], Scope::Record, at(NOON)).unwrap();
    let person: String = sql(&data)
        .query_row("SELECT id FROM people", [], |r| r.get(0))
        .unwrap();
    sql(&data)
        .execute(
            "INSERT INTO person_facts(id, person, scope, source, state, at)
             VALUES ('g', ?1, 'record', 'meet', 'granted', '2026-11-05T12:00:00Z')",
            [&person],
        )
        .unwrap();
    assert_eq!(verdict(&store, Scope::Record), Verdict::Declined);
}

#[test]
fn a_lift_after_a_future_dated_decline_still_allows() {
    let data = tempfile::tempdir().unwrap();
    let store = store(&data);
    no(&store, Scope::Record, Source::Meet, "2030-01-01T00:00:00Z");
    let held = standing(&store, &ana(), Scope::Record).unwrap();
    lift(
        &store,
        &held,
        Scope::Record,
        NOTE,
        at("2026-11-03T12:00:00Z"),
        &[],
    )
    .unwrap();
    assert_eq!(verdict(&store, Scope::Record), Verdict::Allow);
}

#[test]
fn a_lift_with_no_such_person_writes_nothing() {
    let data = tempfile::tempdir().unwrap();
    let store = store(&data);
    no(&store, Scope::Record, Source::Meet, NOON);
    // One person held and one not: neither is lifted.
    let mut people = standing(&store, &ana(), Scope::Record).unwrap();
    people.push(("nobody".into(), None));
    let facts = || -> i64 {
        sql(&data)
            .query_row("SELECT count(*) FROM person_facts", [], |r| r.get(0))
            .unwrap()
    };
    let before = facts();
    let done = lift(&store, &people, Scope::Record, NOTE, at(NOON), &[]).unwrap();
    assert_eq!(done, Lifted::NoPerson);
    assert_eq!(facts(), before);
    assert_eq!(verdict(&store, Scope::Record), Verdict::Declined);
}

#[test]
fn a_told_decline_makes_a_person_the_user_made() {
    let data = tempfile::tempdir().unwrap();
    let store = store(&data);
    tell_decline(&store, &[ana()], Scope::Record, at(NOON)).unwrap();
    tell_decline(&store, &[ana()], Scope::Record, at("2026-11-02T12:05:00Z")).unwrap();
    let made: (String, i64) = sql(&data)
        .query_row(
            "SELECT made_by, (SELECT count(*) FROM person_facts) FROM people",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(made, ("user".to_string(), 1));
    assert_eq!(verdict(&store, Scope::Record), Verdict::Declined);
}
