//! The graph cannot be rebuilt, so it is copied each day, and a lost or unreadable one comes back.

use std::fs;
use std::path::Path;

use brain_index::records::Writer;
use brain_index::store::Restored;
use brain_work::verbs::{self, Claim};
use brain_work::{FILE, Work, copy_today, set_aside};
use jiff::Timestamp;
use jiff::civil::{Date, date};
use tempfile::TempDir;

const DAY: Date = date(2026, 12, 24);

fn at() -> Timestamp {
    "2026-12-25T08:00:00Z".parse().unwrap()
}

fn add(data: &Path, title: &str) {
    let mut work = crate::open(data).unwrap();
    verbs::add(
        &mut work,
        Writer::Person,
        1,
        title,
        None,
        None,
        Claim::default(),
    )
    .unwrap();
}

fn titles(data: &Path) -> Vec<String> {
    let work = crate::open(data).unwrap();
    work.conn()
        .prepare("SELECT title FROM work_nodes ORDER BY id")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn copies(data: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(data.join("work-copies"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// A graph copied with one node, and given another since.
fn copied() -> TempDir {
    let data = crate::data();
    add(data.path(), "print the menu");
    assert!(copy_today(data.path(), DAY).unwrap());
    add(data.path(), "order the flour");
    data
}

fn lose(data: &Path) {
    for end in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(data.join(format!("{FILE}{end}")));
    }
}

#[test]
fn one_copy_is_made_a_day_and_the_newest_seven_stay() {
    let data = copied();
    assert!(!copy_today(data.path(), DAY).unwrap());
    assert_eq!(copies(data.path()), ["1.2026-12-24.db"]);
    for n in 1..=7 {
        let day = DAY.checked_add(jiff::Span::new().days(n)).unwrap();
        assert!(copy_today(data.path(), day).unwrap());
    }
    let left = copies(data.path());
    assert_eq!(left.len(), 7);
    assert!(!left.contains(&"1.2026-12-24.db".to_string()), "{left:?}");
}

#[test]
fn a_lost_graph_comes_back_from_its_copy() {
    let data = copied();
    lose(data.path());
    let made = Work::make_in(data.path(), at()).unwrap();
    assert!(matches!(made, Some(Restored::FromCopy(DAY))), "{made:?}");
    assert_eq!(titles(data.path()), ["print the menu"]);
    assert_eq!(set_aside(data.path()), Vec::<String>::new());
    // Nothing more comes of it: the graph is there.
    assert!(Work::make_in(data.path(), at()).unwrap().is_none());
}

#[test]
fn an_unreadable_graph_is_set_aside_and_comes_back_from_its_copy() {
    let data = copied();
    lose(data.path());
    fs::write(
        data.path().join(FILE),
        b"not a database, and longer than nothing",
    )
    .unwrap();
    let made = Work::make_in(data.path(), at()).unwrap();
    assert!(matches!(made, Some(Restored::FromCopy(DAY))), "{made:?}");
    assert_eq!(titles(data.path()), ["print the menu"]);
    let aside = set_aside(data.path());
    assert_eq!(aside.len(), 1);
    let kept = fs::read(data.path().join(&aside[0])).unwrap();
    assert_eq!(kept, b"not a database, and longer than nothing");
}

#[test]
fn a_graph_cut_to_nothing_comes_back_from_its_copy() {
    let data = copied();
    lose(data.path());
    fs::write(data.path().join(FILE), b"").unwrap();
    Work::make_in(data.path(), at()).unwrap();
    assert_eq!(titles(data.path()), ["print the menu"]);
}

#[test]
fn a_copy_cut_to_nothing_is_passed_over_for_an_older_one() {
    let data = copied();
    assert!(copy_today(data.path(), DAY.tomorrow().unwrap()).unwrap());
    lose(data.path());
    fs::write(data.path().join("work-copies/2.2026-12-25.db"), b"").unwrap();
    let made = Work::make_in(data.path(), at()).unwrap();
    assert!(matches!(made, Some(Restored::FromCopy(DAY))), "{made:?}");
    assert_eq!(titles(data.path()), ["print the menu"]);
}

#[test]
fn a_graph_with_no_copy_that_reads_starts_afresh_and_says_so() {
    let data = copied();
    lose(data.path());
    fs::write(data.path().join("work-copies/1.2026-12-24.db"), b"broken").unwrap();
    let made = Work::make_in(data.path(), at()).unwrap();
    assert!(matches!(made, Some(Restored::Fresh)), "{made:?}");
    assert_eq!(titles(data.path()), Vec::<String>::new());
}

#[test]
fn no_graph_is_no_copy() {
    let data = TempDir::new().unwrap();
    assert!(!copy_today(data.path(), DAY).unwrap());
    assert!(!data.path().join("work-copies").exists());
}
