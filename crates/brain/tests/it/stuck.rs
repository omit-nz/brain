//! Stuck work's seams: `brain stuck put` and `brain stuck saw`, driven on a given clock.

use std::fs;
use std::io::Write;
use std::process::Stdio;

use brain_index::activity::{Activity, WorkRow};

use super::Home;

const NOW: &str = "2026-12-01T00:00:00Z";

fn home() -> Home {
    let h = Home::new();
    h.init();
    h
}

fn put(h: &Home, now: &str, lines: &str) {
    let mut child = h
        .command()
        .args(["--now", now, "stuck", "put"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(lines.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn saw(h: &Home, now: &str, rels: &[&str]) -> std::process::Output {
    let out = h
        .command()
        .args(["--now", now, "stuck", "saw"])
        .args(rels)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

fn work(h: &Home, key: &str) -> Option<WorkRow> {
    Activity::open(&h.home.path().join("data/activity.db"))
        .unwrap()
        .work(key)
        .unwrap()
}

/// Writes a post file as a session or a notes app would, with `extra` frontmatter lines.
fn post_file(h: &Home, room: &str, file: &str, author: &str, extra: &str, body: &str) -> String {
    let dir = h.vault.path().join("rooms").join(room);
    fs::create_dir_all(&dir).unwrap();
    let text = format!(
        "---\nid: 0193a5b0-0000-7000-8000-{:012}\nauthor: {author}\nposted: 2026-12-01T00:00:00Z\ntitle: {body}\nvisibility: private\n{extra}---\n{body}\n",
        file.len()
    );
    fs::write(dir.join(file), text).unwrap();
    format!("rooms/{room}/{file}")
}

const PR: &str = r##"{"key":"pr:1","source":"gh","open":true,"next":"owner","names":["#1"]}"##;

#[test]
fn a_post_naming_an_item_makes_its_author_the_owner() {
    let h = home();
    put(&h, NOW, PR);
    let rel = post_file(
        &h,
        "r",
        "20261201T000000Z-a.md",
        "ana [c4e2a9]",
        "",
        "taking #1",
    );
    saw(&h, NOW, &[&rel]);
    assert_eq!(
        work(&h, "pr:1").unwrap().owner.as_deref(),
        Some("session:ana")
    );
}

#[test]
fn brains_own_stuck_post_moves_nothing() {
    let h = home();
    put(&h, NOW, PR);
    let rel = post_file(
        &h,
        "r",
        "20261201T000000Z-s.md",
        "brain",
        "stuck_of: 4\n",
        "Stuck: #1",
    );
    let rel2 = post_file(
        &h,
        "r",
        "20261201T000001Z-s.md",
        "ana",
        "stuck_of: 5\n",
        "Stuck: #1",
    );
    saw(&h, NOW, &[&rel, &rel2]);
    let w = work(&h, "pr:1").unwrap();
    assert_eq!(w.owner, None);
    assert!(w.moves.is_empty());
}

#[test]
fn a_copy_of_a_post_records_no_second_wait() {
    let h = home();
    put(&h, NOW, PR);
    let rel = post_file(
        &h,
        "r",
        "20261201T000000Z-c.md",
        "ana",
        "copy_of: abc\nposted_in: q\n",
        "taking #1",
    );
    saw(&h, NOW, &[&rel]);
    assert_eq!(work(&h, "pr:1").unwrap().owner, None);
}

#[test]
fn a_room_post_deleted_changes_nothing() {
    let h = home();
    put(&h, NOW, PR);
    let before = work(&h, "pr:1");
    saw(&h, NOW, &["rooms/r/20261201T000000Z-gone.md"]);
    assert_eq!(work(&h, "pr:1"), before);
}

#[test]
fn a_hidden_room_file_is_no_post() {
    let h = home();
    put(&h, NOW, PR);
    let rel = post_file(&h, "r", ".20261201T000000Z-h.md", "ana", "", "taking #1");
    saw(&h, NOW, &[&rel]);
    assert_eq!(work(&h, "pr:1").unwrap().owner, None);
}

#[test]
fn one_unreadable_need_stops_nothing() {
    let h = home();
    let dir = h.vault.path().join("needs");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("bad.md"), "---\ntitle: [unclosed\n---\nbody\n").unwrap();
    fs::write(
        dir.join("good.md"),
        "---\ntitle: a call\nsaid: 2026-12-01\nreview: 2026-12-04\nstatus: open\n---\nbody\n",
    )
    .unwrap();
    let out = saw(&h, NOW, &["needs/bad.md", "needs/good.md"]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("needs/bad.md"));
    assert!(work(&h, "need:good").unwrap().open);
    assert_eq!(work(&h, "need:bad"), None);
}

#[test]
fn a_need_file_removed_closes_its_item_through_saw() {
    let h = home();
    let dir = h.vault.path().join("needs");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("x.md"),
        "---\ntitle: x\nreview: 2026-12-04\nstatus: open\n---\n",
    )
    .unwrap();
    saw(&h, NOW, &["needs/x.md"]);
    fs::remove_file(dir.join("x.md")).unwrap();
    saw(&h, NOW, &["needs/x.md"]);
    assert!(!work(&h, "need:x").unwrap().open);
}
