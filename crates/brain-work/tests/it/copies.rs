//! The graph cannot be rebuilt, so it is copied each day, and a lost or unreadable one comes back.

use std::fs;
use std::path::Path;
use std::time::Duration;

use brain_index::db::{self, Durability, Newer};
use brain_index::records::Writer;
use brain_index::store::{Kept, Restored};
use brain_work::verbs::{self, Claim};
use brain_work::{FILE, MIGRATIONS, Work, copy_today, set_aside};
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

/// Going back to 0.14.x, as `docs/work.md` tells it, with the six steps that release has standing
/// for it: a copy made since the step for notices ahead stops the restore, and one made before it
/// comes back.
#[test]
fn going_back_takes_a_copy_made_before_the_step_for_notices_ahead() {
    let released = Kept {
        file: FILE,
        copies: "work-copies",
        migrations: &MIGRATIONS[..6],
    };
    let data = TempDir::new().unwrap();
    let path = data.path().join(FILE);
    let old = db::open(&path, released.migrations, Durability::Full).unwrap();
    old.execute_batch("INSERT INTO work_nodes(id, title, created_at) VALUES ('n', 'before', 1)")
        .unwrap();
    let open = || db::open_current(&path, released.migrations, Duration::from_secs(5));
    assert!(released.copy_today(data.path(), DAY, open).unwrap());
    drop(old);

    Work::make_in(data.path(), at()).unwrap();
    add(data.path(), "after");
    assert!(copy_today(data.path(), DAY.tomorrow().unwrap()).unwrap());

    lose(data.path());
    let stopped = released.restore(data.path(), |_, _| Ok(())).unwrap_err();
    assert!(stopped.downcast_ref::<Newer>().is_some(), "{stopped:#}");

    fs::remove_file(data.path().join("work-copies/2.2026-12-25.db")).unwrap();
    let back = released.restore(data.path(), |_, _| Ok(())).unwrap();
    assert!(matches!(back, Restored::FromCopy(DAY)), "{back:?}");
    let conn = db::open_current(&path, released.migrations, Duration::from_secs(5)).unwrap();
    let title: String = conn
        .query_row("SELECT title FROM work_nodes", [], |r| r.get(0))
        .unwrap();
    assert_eq!(title, "before");
}

/// Going back to 0.14.x with the graph the update left, by the steps `docs/work.md` numbers.
#[test]
fn going_back_takes_the_graph_the_update_left_and_keeps_it() {
    let page: Vec<&str> = include_str!("../../../../docs/work.md")
        .split_whitespace()
        .collect();
    let page = page.join(" ");
    for step in [
        "copy `work.db.v6` out of brain's data folder",
        "into brain's data folder as `work.db`",
    ] {
        assert!(page.contains(step), "{step}");
    }

    let released = Kept {
        file: FILE,
        copies: "work-copies",
        migrations: &MIGRATIONS[..6],
    };
    let (data, aside) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let path = data.path().join(FILE);
    let old = db::open(&path, released.migrations, Durability::Full).unwrap();
    let node = "INSERT INTO work_nodes(id, title, created_at) VALUES (?1, ?1, 1)";
    old.execute(node, ["1 yesterday"]).unwrap();
    let open = || db::open_current(&path, released.migrations, Duration::from_secs(5));
    assert!(released.copy_today(data.path(), DAY, open).unwrap());
    old.execute(node, ["2 today"]).unwrap();
    drop(old);
    Work::make_in(data.path(), at()).unwrap();
    add(data.path(), "after the update");
    assert!(copy_today(data.path(), DAY.tomorrow().unwrap()).unwrap());

    let left = data.path().join(format!("{FILE}.v6"));
    let saved = aside.path().join("work.db.v6");
    fs::copy(&left, &saved).unwrap();
    for end in ["", "-wal", "-shm"] {
        let name = format!("{FILE}{end}");
        if data.path().join(&name).exists() {
            fs::rename(data.path().join(&name), aside.path().join(&name)).unwrap();
        }
    }
    let since = "work-copies/2.2026-12-25.db";
    fs::rename(data.path().join(since), aside.path().join("since.db")).unwrap();
    fs::copy(&saved, &path).unwrap();

    // A later start finds what the update left as written before it, and deletes it.
    let file = fs::File::options().write(true).open(&left).unwrap();
    file.set_modified(std::time::SystemTime::UNIX_EPOCH)
        .unwrap();
    drop(file);
    let conn = db::open(&path, released.migrations, Durability::Full).unwrap();
    let titles: Vec<String> = conn
        .prepare("SELECT title FROM work_nodes ORDER BY title")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(titles, ["1 yesterday", "2 today"]);
    assert!(!left.exists());
    assert!(saved.is_file());
}
