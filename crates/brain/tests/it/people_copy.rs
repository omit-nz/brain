//! A no is in a copy of the store soon after it is told, so a restore does not forget it.

use std::fs;
use std::path::PathBuf;

use rusqlite::Connection;
use serde_json::json;

use crate::Home;
use crate::daemon::{Daemon, until};
use crate::share::two;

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
    let mut found: Vec<PathBuf> = fs::read_dir(h.home.path().join("data").join("store-copies"))
        .map(|d| d.map(|e| e.unwrap().path()).collect())
        .unwrap_or_default();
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
    d.wait_for_passes(1);
    decline(&h, "Ana Example", "room-one");
    wait_for(&h, &d, 1);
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
    let folder = h.home.path().join("data").join("store-copies");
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
    let held = copies(&h);
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert_eq!(copies(&h), held);
    let meta = brain_index::store::Store::open(&h.home.path().join("data"))
        .unwrap()
        .meta("people.copied")
        .unwrap();
    assert_eq!(meta, None);
}
