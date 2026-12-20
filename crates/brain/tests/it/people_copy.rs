//! A no is in a copy of the store soon after it is told, so a restore does not forget it.

use std::fs;
use std::path::PathBuf;

use rusqlite::Connection;
use serde_json::json;

use brain_platform::clock::{Clock, SystemClock};

use crate::Home;
use crate::daemon::{Daemon, until};
use crate::share::two;

fn allowed(h: &Home, name: &str) -> bool {
    let asked = json!({"scope": "record", "who": [{"names": [name]}]});
    let out = h
        .brain()
        .args(["people", "may-record"])
        .write_stdin(asked.to_string())
        .output()
        .unwrap();
    out.status.code() == Some(0)
}

fn decline(h: &Home, name: &str, room: &str) {
    let told =
        json!({"scope": "record", "source": "meet", "evidence": room, "who": [{"names": [name]}]});
    let out = h
        .brain()
        .args(["people", "note-decline"])
        .write_stdin(told.to_string())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
}

fn copies(h: &Home) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(
        h.home
            .path()
            .join("data")
            .join(brain_index::files::BRAIN_COPIES),
    )
    .map(|d| d.map(|e| e.unwrap().path()).collect())
    .unwrap_or_default();
    // A copy is `<number>.<day>.db`; a file being written beside it is no copy yet.
    found.retain(|p| {
        let name = p.file_name().unwrap().to_string_lossy();
        name.ends_with(".db") && name.starts_with(|c: char| c.is_ascii_digit())
    });
    found.sort_by_key(|p| {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        name.split('.').next().unwrap().parse::<u64>().unwrap_or(0)
    });
    found
}

/// How many nos the newest copy holds, 0 when there is none.
fn copied_nos(h: &Home) -> i64 {
    copies(h).last().map_or(0, |copy| {
        Connection::open(copy)
            .and_then(|c| {
                c.query_row(
                    "SELECT count(*) FROM person_facts WHERE state = 'declined'",
                    [],
                    |r| r.get(0),
                )
            })
            .unwrap_or(0)
    })
}

fn daemon(h: &Home) -> Daemon {
    Daemon::start_with(h, &[("BRAIN_TEST_DECLINE_LOOK_MS", "50")])
}

/// Waits for the day's first copy, which the daemon makes whatever was said, so a no told after
/// it is in a copy only if the daemon copied again for it.
fn first_copy(h: &Home, d: &Daemon) {
    until(
        "the day's first copy",
        || !copies(h).is_empty(),
        || d.stderr(),
    );
}

fn wait_for(h: &Home, d: &Daemon, nos: i64) {
    until(
        &format!("{nos} nos in the newest copy"),
        || copied_nos(h) == nos,
        || d.stderr(),
    );
}

#[test]
fn a_decline_is_copied_by_the_daemon_and_a_restore_keeps_it() {
    let h = two();
    let d = daemon(&h);
    first_copy(&h, &d);
    decline(&h, "Ana Example", "room-one");
    wait_for(&h, &d, 1);
    // The store is lost, and what the copy brings back still says no.
    drop(d);
    let data = h.home.path().join("data");
    for tail in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(data.join(format!("brain.db{tail}")));
    }
    brain_index::store::restore(&data, SystemClock.today()).unwrap();
    assert!(!allowed(&h, "Ana Example"));
}

#[test]
fn a_second_decline_is_copied_too() {
    let h = two();
    let d = daemon(&h);
    d.wait_for_passes(1);
    decline(&h, "Ana Example", "room-one");
    wait_for(&h, &d, 1);
    decline(&h, "Lee Example", "room-two");
    wait_for(&h, &d, 2);
}

#[test]
fn many_declines_leave_the_daily_copies_alone() {
    let h = two();
    let folder = h
        .home
        .path()
        .join("data")
        .join(brain_index::files::BRAIN_COPIES);
    fs::create_dir_all(&folder).unwrap();
    let earlier: Vec<PathBuf> = (1..=6)
        .map(|n| {
            let path = folder.join(format!("{n}.2026-01-0{n}.db"));
            fs::write(&path, format!("copy {n}")).unwrap();
            path
        })
        .collect();
    let d = daemon(&h);
    d.wait_for_passes(1);
    for n in 0..9 {
        decline(&h, &format!("Guest Number{n}"), &format!("room-{n}"));
    }
    wait_for(&h, &d, 9);
    for (n, path) in earlier.iter().enumerate() {
        assert_eq!(fs::read_to_string(path).unwrap(), format!("copy {}", n + 1));
    }
    // The six earlier days and today's, no more.
    assert_eq!(copies(&h).len(), 7);
}

#[test]
fn a_decline_with_the_daemon_down_is_copied_when_it_starts() {
    let h = two();
    // Today's copy is made already, without the no, so the start-up daily copy leaves it be.
    brain_index::store::copy_today(&h.home.path().join("data"), SystemClock.today()).unwrap();
    decline(&h, "Ana Example", "room-one");
    assert_eq!(copied_nos(&h), 0);
    let d = daemon(&h);
    wait_for(&h, &d, 1);
}

#[test]
fn no_decline_makes_no_extra_copy() {
    let h = two();
    let d = daemon(&h);
    d.wait_for_passes(1);
    // The day's first copy is made at start, and a slow disk makes it after the first pass.
    until("the day's copy", || !copies(&h).is_empty(), || d.stderr());
    let held = copies(&h);
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert_eq!(copies(&h), held);
    let meta = brain_index::store::Store::open(&h.home.path().join("data"))
        .unwrap()
        .meta("people.copied")
        .unwrap();
    assert_eq!(meta, None);
}

#[test]
fn a_copy_that_keeps_failing_is_said_once() {
    let h = two();
    let folder = h
        .home
        .path()
        .join("data")
        .join(brain_index::files::BRAIN_COPIES);
    let _ = fs::remove_dir_all(&folder);
    fs::write(&folder, "not a folder").unwrap();
    let d = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_DECLINE_LOOK_MS", "50"),
            ("BRAIN_TEST_REQUEST_EVERY_MS", "50"),
        ],
    );
    d.wait_for_passes(1);
    decline(&h, "Ana Example", "room-one");
    until(
        "the failure said",
        || d.stderr().contains("copying after a no failed"),
        || d.stderr(),
    );
    std::thread::sleep(std::time::Duration::from_millis(600));
    assert_eq!(d.stderr().matches("copying after a no failed").count(), 1);
}
