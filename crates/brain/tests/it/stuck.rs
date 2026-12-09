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

/// The rule table as the spec states it (spec:121-130): what `stuck rules` must print, so a
/// replay outside the binary reads the table and never restates it.
#[test]
fn stuck_rules_lists_every_row() {
    let h = home();
    let rows: Vec<serde_json::Value> = serde_json::from_str(&h.run(&["stuck", "rules"])).unwrap();
    let got: Vec<(String, String, Option<i64>, String)> = rows
        .iter()
        .map(|r| {
            (
                r["reason"].as_str().unwrap().to_string(),
                r["limit"]["kind"].as_str().unwrap().to_string(),
                r["limit"]["secs"].as_i64(),
                r["raised_to"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let row = |reason: &str, kind: &str, secs: Option<i64>, to: &str| {
        (reason.to_string(), kind.to_string(), secs, to.to_string())
    };
    assert_eq!(
        got,
        vec![
            row("OwnerStopped", "learned", Some(2 * 3600), "owner"),
            row("WaitsOnPerson", "learned", Some(3600), "person"),
            row("AskWent", "fixed", Some(0), "person"),
            row("SetToMove", "learned", Some(6 * 3600), "owner"),
            row("PastDate", "at", None, "next"),
            row("Replaced", "learned", Some(24 * 3600), "owner"),
            row("AskedLongAgo", "at", None, "person"),
            row("SourceSilent", "fixed", Some(3 * 3600), "person"),
        ]
    );
    assert_eq!(rows[0]["action"], "restart {owner} or hand it on");
    assert_eq!(
        rows[0]["moved_by"],
        serde_json::json!(["Read", "Owner", "Progress", "Close"])
    );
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
    let id = file
        .bytes()
        .fold(0u64, |a, b| a.wrapping_mul(31).wrapping_add(b.into()))
        % 1_000_000_000_000;
    let text = format!(
        "---\nid: 0193a5b0-0000-7000-8000-{id:012}\nauthor: {author}\nposted: 2026-12-01T00:00:00Z\ntitle: {body}\nvisibility: private\n{extra}---\n{body}\n"
    );
    fs::write(dir.join(file), text).unwrap();
    format!("rooms/{room}/{file}")
}

const PR: &str = r##"{"key":"pr:1","source":"gh","open":true,"next":"owner","names":["#1"]}"##;

#[test]
fn a_refused_put_line_is_named_by_number() {
    let h = home();
    let mut child = h
        .command()
        .args(["--now", NOW, "stuck", "put"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let bad = r#"{"key":"need:x","source":"gh","open":true,"next":"owner"}"#;
    write!(child.stdin.take().unwrap(), "{PR}\n\n{bad}\n").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("line 3 not taken"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(work(&h, "pr:1").is_some());
}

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

fn waits(h: &Home, rule: &str, source: &str) -> Vec<jiff::SignedDuration> {
    Activity::open(&h.home.path().join("data/activity.db"))
        .unwrap()
        .waits(rule, source, 50)
        .unwrap()
}

const PR_BO: &str = r##"{"key":"pr:1","source":"gh","open":true,"next":"owner","owner":"session:bo","names":["#1"]}"##;

#[test]
fn a_copy_of_a_post_records_no_second_wait() {
    let h = home();
    put(&h, NOW, PR_BO);
    let first = post_file(&h, "r", "20261201T010000Z-o.md", "ana", "", "taking #1");
    saw(&h, "2026-12-01T01:00:00Z", &[&first]);
    let copy = post_file(
        &h,
        "q",
        "20261201T020000Z-c.md",
        "ana",
        "copy_of: 0193a5b0\nposted_in: r\n",
        "taking #1",
    );
    saw(&h, "2026-12-01T02:00:00Z", &[&copy]);
    let w = work(&h, "pr:1").unwrap();
    assert_eq!(w.owner.as_deref(), Some("session:ana"));
    let read: jiff::Timestamp = "2026-12-01T01:00:00Z".parse().unwrap();
    assert!(
        w.moves.contains(&("Read".to_string(), read)),
        "{:?}",
        w.moves
    );
    assert_eq!(waits(&h, "OwnerStopped", "gh").len(), 1);
}

#[test]
fn saw_marks_the_newest_post_it_took_and_no_later_than_now() {
    let h = home();
    let a = post_file(&h, "r", "20261201T010000Z-a.md", "ana", "", "hello");
    let b = post_file(&h, "r", "20261201T030000Z-b.md", "ana", "", "hello");
    saw(&h, "2026-12-01T02:00:00Z", &[&b, &a]);
    let taken = |h: &Home| {
        Activity::open(&h.home.path().join("data/activity.db"))
            .unwrap()
            .posts_taken_at()
            .unwrap()
    };
    assert_eq!(taken(&h), Some("2026-12-01T02:00:00Z".parse().unwrap()));
    saw(&h, "2026-12-01T04:00:00Z", &[&a]);
    assert_eq!(taken(&h), Some("2026-12-01T02:00:00Z".parse().unwrap()));
    saw(&h, "2026-12-01T04:00:00Z", &[&b]);
    assert_eq!(taken(&h), Some("2026-12-01T03:00:00Z".parse().unwrap()));
}

#[test]
fn a_post_taken_late_counts_from_its_posting_time() {
    let h = home();
    put(&h, NOW, PR_BO);
    let rel = post_file(&h, "r", "20261201T010000Z-l.md", "ana", "", "taking #1");
    saw(&h, "2026-12-01T06:00:00Z", &[&rel]);
    let w = work(&h, "pr:1").unwrap();
    let posted: jiff::Timestamp = "2026-12-01T01:00:00Z".parse().unwrap();
    assert!(
        w.moves.contains(&("Owner".to_string(), posted)),
        "{:?}",
        w.moves
    );
    assert_eq!(
        waits(&h, "OwnerStopped", "gh"),
        vec![jiff::SignedDuration::from_hours(1)]
    );
}

#[test]
fn a_reopen_is_a_new_event() {
    let h = home();
    let dir = h.vault.path().join("needs");
    fs::create_dir_all(&dir).unwrap();
    let need = |status: &str, review: &str| {
        fs::write(
            dir.join("x.md"),
            format!("---\ntitle: x\nsaid: 2026-12-01\nreview: {review}\nstatus: {status}\n---\n"),
        )
        .unwrap();
    };
    need("open", "2026-12-04");
    saw(&h, NOW, &["needs/x.md"]);
    need("done", "2026-12-04");
    saw(&h, "2026-12-05T12:00:00Z", &["needs/x.md"]);
    need("open", "2026-12-06");
    saw(&h, "2026-12-05T13:00:00Z", &["needs/x.md"]);
    need("done", "2026-12-06");
    saw(&h, "2026-12-07T12:00:00Z", &["needs/x.md"]);
    assert_eq!(waits(&h, "AskedLongAgo", "brain").len(), 2);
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
    fs::write(dir.join("bad.md"), [0xff, 0xfe, 0x00, 0x41]).unwrap();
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
fn each_by_change_of_a_need_records_its_wait() {
    let h = home();
    let dir = h.vault.path().join("needs");
    fs::create_dir_all(&dir).unwrap();
    let need = |by: &str| {
        let text = format!("---\ntitle: x\nreview: 2026-12-20\nby: {by}\nstatus: open\n---\n");
        fs::write(dir.join("x.md"), text).unwrap();
    };
    need("2026-12-02");
    saw(&h, NOW, &["needs/x.md"]);
    need("2026-12-04");
    saw(&h, "2026-12-03T00:00:00Z", &["needs/x.md"]);
    need("2026-12-06");
    saw(&h, "2026-12-05T00:00:00Z", &["needs/x.md"]);
    assert_eq!(waits(&h, "PastDate", "brain").len(), 2);
}

#[test]
fn two_need_files_differing_by_md_are_two_items() {
    let h = home();
    let dir = h.vault.path().join("needs");
    fs::create_dir_all(&dir).unwrap();
    let need = "---\ntitle: x\nreview: 2026-12-04\nstatus: open\n---\n";
    fs::write(dir.join("a.md"), need).unwrap();
    fs::write(dir.join("a.md.md"), need).unwrap();
    saw(&h, NOW, &["needs/a.md", "needs/a.md.md"]);
    fs::remove_file(dir.join("a.md.md")).unwrap();
    saw(&h, NOW, &["needs/a.md.md"]);
    assert!(work(&h, "need:a").unwrap().open);
    assert!(!work(&h, "need:a.md").unwrap().open);
}

#[test]
fn a_name_with_no_letter_or_digit_ties_nothing() {
    let h = home();
    put(
        &h,
        NOW,
        r##"{"key":"pr:1","source":"gh","open":true,"next":"owner","names":["", "#"]}"##,
    );
    let post = post_file(&h, "r", "20261201T010000Z-a.md", "ana", "", "taking #2.");
    saw(&h, "2026-12-01T01:00:00Z", &[&post]);
    assert_eq!(work(&h, "pr:1").unwrap().owner, None);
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

#[test]
fn a_need_file_written_again_after_its_removal_is_a_new_need() {
    let h = home();
    let dir = h.vault.path().join("needs");
    fs::create_dir_all(&dir).unwrap();
    let body = "---\ntitle: x\nreview: 2026-11-04\nstatus: open\n---\n";
    fs::write(dir.join("x.md"), body).unwrap();
    saw(&h, "2026-11-01T09:00:00Z", &["needs/x.md"]);
    fs::remove_file(dir.join("x.md")).unwrap();
    saw(&h, "2026-11-02T09:00:00Z", &["needs/x.md"]);
    fs::write(dir.join("x.md"), body.replace("2026-11-04", "2026-12-20")).unwrap();
    saw(&h, "2026-12-01T09:00:00Z", &["needs/x.md"]);
    let again = work(&h, "need:x").unwrap();
    assert!(again.open);
    assert_eq!(again.first_seen.to_string(), "2026-12-01T09:00:00Z");
}

#[cfg(unix)]
#[test]
fn a_need_file_named_with_a_line_break_is_not_taken() {
    let h = home();
    let dir = h.vault.path().join("needs");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("a\nb.md"),
        "---\ntitle: x\nreview: 2026-12-04\nstatus: open\n---\n",
    )
    .unwrap();
    saw(&h, NOW, &["needs/a\nb.md"]);
    assert_eq!(work(&h, "need:a\nb"), None);
}

#[test]
fn a_need_file_named_with_a_line_separator_is_not_taken() {
    let h = home();
    let dir = h.vault.path().join("needs");
    fs::create_dir_all(&dir).unwrap();
    let name = "a\u{2028}b.md";
    fs::write(
        dir.join(name),
        "---\ntitle: x\nreview: 2026-12-04\nstatus: open\n---\n",
    )
    .unwrap();
    saw(&h, NOW, &[&format!("needs/{name}")]);
    assert_eq!(work(&h, "need:a\u{2028}b"), None);
}

/// A store from a newer brain is an error the reader shows, never "no stalls".
#[test]
fn a_store_from_a_newer_brain_is_an_error_not_no_stalls() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("activity.db");
    drop(Activity::open(&path).unwrap());
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute(
        "UPDATE meta SET value = '999' WHERE key = 'schema_version'",
        [],
    )
    .unwrap();
    drop(conn);
    assert!(brain::stuck::line::open_stalls(&path).is_err());
}

/// `brain stuck tick`'s posts: to the live owner's room, else the slips room, else nowhere.
mod posting {
    use std::fs;

    use jiff::{SignedDuration, Timestamp};

    use super::{NOW, PR_BO, home, post_file, put, saw};
    use crate::Home;

    fn at(hours: i64) -> String {
        (NOW.parse::<Timestamp>().unwrap() + SignedDuration::from_hours(hours)).to_string()
    }

    fn slips_room(h: &Home, room: &str) {
        let path = h.home.path().join("config/config.toml");
        let config = fs::read_to_string(&path).unwrap();
        fs::write(&path, format!("{config}\n[rooms]\nslips = \"{room}\"\n")).unwrap();
    }

    /// `reader` reads `room` at `now`.
    fn reads(h: &Home, room: &str, reader: &str, now: &str) {
        h.run(&[
            "--now", now, "room", "post", "--room", room, "--as", reader, "up",
        ]);
        h.run(&["--now", now, "room", "new", "--room", room, "--as", reader]);
    }

    fn tick(h: &Home, now: &str) -> String {
        h.run(&["--now", now, "stuck", "tick"]).trim().to_string()
    }

    /// The stall posts in `room`.
    fn stalls_in(h: &Home, room: &str) -> Vec<String> {
        let Ok(entries) = fs::read_dir(h.vault.path().join("rooms").join(room)) else {
            return Vec::new();
        };
        entries
            .map(|e| fs::read_to_string(e.unwrap().path()).unwrap())
            .filter(|p| p.contains("stuck_of: "))
            .collect()
    }

    const ANYONE: &str =
        r#"{"key":"pr:1","source":"gh","open":true,"next":"anyone","owner":"session:ana"}"#;
    const OWNER: &str =
        r#"{"key":"pr:1","source":"gh","open":true,"next":"owner","owner":"session:ana"}"#;

    #[test]
    fn a_raise_posts_to_the_live_owners_home_room() {
        let h = home();
        slips_room(&h, "slips-inbox");
        put(&h, NOW, ANYONE);
        reads(&h, "lane-ana", "ana", &at(5));
        assert_eq!(tick(&h, &at(6)), "1 stall posted");
        let posts = stalls_in(&h, "lane-ana");
        assert_eq!(posts.len(), 1, "{posts:?}");
        assert!(posts[0].contains("author: brain"), "{}", posts[0]);
        assert!(posts[0].contains("Stuck: pr:1."), "{}", posts[0]);
        assert!(stalls_in(&h, "slips-inbox").is_empty());
    }

    #[test]
    fn a_raise_for_a_stopped_owner_posts_to_the_slips_room() {
        let h = home();
        slips_room(&h, "slips-inbox");
        put(&h, NOW, OWNER);
        reads(&h, "lane-ana", "ana", NOW);
        assert_eq!(tick(&h, &at(3)), "1 stall posted");
        let posts = stalls_in(&h, "slips-inbox");
        assert_eq!(posts.len(), 1, "{posts:?}");
        assert!(
            posts[0].contains("Its owner ana stopped reading"),
            "{}",
            posts[0]
        );
        assert!(stalls_in(&h, "lane-ana").is_empty());
    }

    #[test]
    fn with_no_slips_room_a_raise_is_chat_only() {
        let h = home();
        put(&h, NOW, OWNER);
        reads(&h, "lane-ana", "ana", NOW);
        assert_eq!(tick(&h, &at(3)), "0 stalls posted");
        assert!(stalls_in(&h, "lane-ana").is_empty());
        let open = brain_index::activity::Activity::open(&h.home.path().join("data/activity.db"))
            .unwrap()
            .open_stuck()
            .unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].posting, None);
    }

    fn db(h: &Home) -> rusqlite::Connection {
        rusqlite::Connection::open(h.home.path().join("data/activity.db")).unwrap()
    }

    /// Deletes the stall posts in `room`.
    fn unpost(h: &Home, room: &str) {
        for e in fs::read_dir(h.vault.path().join("rooms").join(room)).unwrap() {
            let p = e.unwrap().path();
            if fs::read_to_string(&p).unwrap().contains("stuck_of: ") {
                fs::remove_file(p).unwrap();
            }
        }
    }

    #[test]
    fn a_post_taken_again_keeps_its_stall_and_posts_nothing() {
        let h = home();
        slips_room(&h, "slips-inbox");
        put(&h, NOW, PR_BO);
        let post = post_file(&h, "r", "20261201T010000Z-a.md", "ana", "", "taking #1");
        saw(&h, &at(1), &[&post]);
        assert_eq!(tick(&h, &at(4)), "1 stall posted");
        // The daemon's start scan takes the newest post again.
        saw(&h, &at(5), &[&post]);
        assert_eq!(tick(&h, &at(5)), "0 stalls posted");
        assert_eq!(stalls_in(&h, "slips-inbox").len(), 1);
        let cleared: i64 = db(&h)
            .query_row(
                "SELECT count(*) FROM stuck WHERE cleared IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(cleared, 0);
    }

    /// A post written after the daemon's clock keeps its id until the mark passes the written
    /// second, so a start scan that reads it again takes nothing twice.
    #[test]
    fn a_post_dated_ahead_keeps_its_id_while_the_scan_still_reads_it() {
        let h = home();
        put(&h, NOW, PR_BO);
        let ahead = post_file(&h, "r", "20261201T050000Z-a.md", "ana", "", "taking #1");
        saw(&h, &at(1), &[&ahead]);
        let next = post_file(&h, "r", "20261201T020000Z-b.md", "ana", "", "hello");
        saw(&h, &at(2), &[&next]);
        let ids: i64 = db(&h)
            .query_row("SELECT count(*) FROM post_ids", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ids, 2);
    }

    #[test]
    fn a_post_that_fails_to_be_taken_is_taken_by_the_next_start_scan() {
        let h = home();
        put(&h, NOW, PR_BO);
        tick(&h, &at(4));
        // A stall the store cannot read fails the post that touches its piece.
        let broken = db(&h).execute("UPDATE stuck SET holds = 'x'", []).unwrap();
        assert_eq!(broken, 1);
        let failing = post_file(&h, "r", "20261201T050000Z-a.md", "ana", "", "taking #1");
        let fine = post_file(&h, "r", "20261201T060000Z-b.md", "ana", "", "hello");
        saw(&h, &at(7), &[&failing, &fine]);
        let taken = brain_index::activity::Activity::open(&h.home.path().join("data/activity.db"))
            .unwrap()
            .posts_taken_at()
            .unwrap();
        assert_eq!(taken, Some(at(5).parse().unwrap()));
    }

    #[test]
    fn a_posted_stall_is_not_posted_again() {
        let h = home();
        put(&h, NOW, ANYONE);
        reads(&h, "lane-ana", "ana", &at(5));
        assert_eq!(tick(&h, &at(6)), "1 stall posted");
        unpost(&h, "lane-ana");
        // Ana is still live, so a second post would go to her room.
        reads(&h, "lane-ana", "ana", &at(7));
        assert_eq!(tick(&h, &at(7)), "0 stalls posted");
        assert!(stalls_in(&h, "lane-ana").is_empty());
    }

    #[test]
    fn a_crash_before_the_write_posts_on_the_next_tick() {
        // Kept as the room a write was going to, or cleared by a write that failed.
        for kept in ["lane-ana", ""] {
            let h = home();
            put(&h, NOW, ANYONE);
            reads(&h, "lane-ana", "ana", &at(5));
            assert_eq!(tick(&h, &at(6)), "1 stall posted");
            unpost(&h, "lane-ana");
            db(&h)
                .execute("UPDATE stuck SET posted = NULL, posting = ?1", [kept])
                .unwrap();
            assert_eq!(tick(&h, &at(6)), "1 stall posted", "{kept:?}");
            assert_eq!(stalls_in(&h, "lane-ana").len(), 1, "{kept:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_stall_whose_room_cannot_be_read_holds_back_only_itself() {
        let h = home();
        put(&h, NOW, ANYONE);
        put(
            &h,
            NOW,
            r#"{"key":"pr:2","source":"gh","open":true,"next":"anyone","owner":"session:bo"}"#,
        );
        reads(&h, "lane-ana", "ana", &at(5));
        reads(&h, "lane-bo", "bo", &at(5));
        assert_eq!(tick(&h, &at(6)), "2 stalls posted");
        unpost(&h, "lane-bo");
        db(&h)
            .execute("UPDATE stuck SET posted = NULL", [])
            .unwrap();
        let rooms = h.vault.path().join("rooms");
        fs::rename(rooms.join("lane-ana"), h.vault.path().join("elsewhere")).unwrap();
        std::os::unix::fs::symlink(h.vault.path().join("elsewhere"), rooms.join("lane-ana"))
            .unwrap();
        assert_eq!(tick(&h, &at(6)), "1 stall posted");
        assert_eq!(stalls_in(&h, "lane-bo").len(), 1);
    }

    #[test]
    fn a_grown_stall_posts_nothing_new_through_tick() {
        let h = home();
        slips_room(&h, "slips-inbox");
        put(
            &h,
            NOW,
            r#"{"key":"pr:1","source":"gh","open":true,"next":"anyone"}"#,
        );
        assert_eq!(tick(&h, &at(6)), "0 stalls posted");
        put(&h, &at(7), ANYONE);
        assert_eq!(tick(&h, &at(9)), "0 stalls posted");
        let open = brain_index::activity::Activity::open(&h.home.path().join("data/activity.db"))
            .unwrap()
            .open_stuck()
            .unwrap();
        assert_eq!(open[0].reason, "OwnerStopped");
        assert!(stalls_in(&h, "slips-inbox").is_empty());
        assert!(stalls_in(&h, "lane-ana").is_empty());
    }

    #[test]
    fn a_crash_between_posting_and_posted_posts_once() {
        let h = home();
        put(&h, NOW, ANYONE);
        reads(&h, "lane-ana", "ana", &at(5));
        assert_eq!(tick(&h, &at(6)), "1 stall posted");
        // A crash after writing and before marking leaves the room kept and no posted time.
        let db = rusqlite::Connection::open(h.home.path().join("data/activity.db")).unwrap();
        assert_eq!(db.execute("UPDATE stuck SET posted = NULL", []).unwrap(), 1);
        let later =
            (at(6).parse::<Timestamp>().unwrap() + SignedDuration::from_mins(1)).to_string();
        assert_eq!(tick(&h, &later), "0 stalls posted");
        assert_eq!(stalls_in(&h, "lane-ana").len(), 1);
        let unmarked: i64 = db
            .query_row("SELECT count(*) FROM stuck WHERE posted IS NULL", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(unmarked, 0);
    }
}

/// The tick and the stall half of `recompute`, on a store and a given clock.
mod raising {
    use brain::stuck::item::{NeedFile, on_need, on_post, parse_item, put_item};
    use brain::stuck::limits::CEILING;
    use brain::stuck::rules::{RULES, To};
    use brain::stuck::tick::{Raised, tick};
    use brain_index::activity::{Activity, Stuck};
    use jiff::tz::TimeZone;
    use jiff::{SignedDuration, Timestamp};

    fn t(hours: i64) -> Timestamp {
        "2026-12-01T00:00:00Z".parse::<Timestamp>().unwrap() + SignedDuration::from_hours(hours)
    }

    fn store() -> (tempfile::TempDir, Activity) {
        let dir = tempfile::tempdir().unwrap();
        let act = Activity::open(&dir.path().join("activity.db")).unwrap();
        (dir, act)
    }

    /// Puts item `key` with `fields` (each starting with a comma) at hour `at`.
    fn put(act: &Activity, key: &str, fields: &str, at: i64) {
        let item = parse_item(&format!(
            r#"{{"key":"{key}","source":"gh","open":true{fields}}}"#
        ))
        .unwrap();
        put_item(act, &RULES, &item, &format!("{key}@{at}"), t(at)).unwrap();
    }

    fn need(status: &str, review: &str, text: &str) -> NeedFile {
        NeedFile {
            status: status.into(),
            said: Some("2026-12-01".into()),
            review: Some(review.into()),
            text: text.into(),
            ..NeedFile::default()
        }
    }

    fn take(act: &Activity, key: &str, file: NeedFile, at: i64) {
        on_need(
            act,
            &RULES,
            key,
            Some(file),
            &format!("{key}@{at}"),
            t(at),
            &TimeZone::UTC,
        )
        .unwrap();
    }

    fn run_reading(
        act: &Activity,
        now: Timestamp,
        read: &dyn Fn(&str) -> Option<Timestamp>,
    ) -> Vec<Raised> {
        tick(act, &RULES, now, read).unwrap()
    }

    fn run(act: &Activity, now: Timestamp) -> Vec<Raised> {
        run_reading(act, now, &|_| None)
    }

    fn open(act: &Activity) -> Vec<Stuck> {
        act.open_stuck().unwrap()
    }

    /// Chosen (chief of staff, 9 Dec): a tick with the clock gone back finds nothing due on a
    /// lone stall's piece, so the stall stays and nothing is raised twice.
    #[test]
    fn a_tick_with_the_clock_back_keeps_a_lone_stall() {
        let (_d, act) = store();
        put(&act, "pr:1", r#","next":"anyone""#, 0);
        run(&act, t(7));
        let first = open(&act);
        assert_eq!(first.len(), 1);
        assert!(run(&act, t(3)).is_empty());
        assert_eq!(open(&act), first);
    }

    /// Chosen (chief of staff, 9 Dec): with a second row on the piece due before a clock gone
    /// back, the tick settles the piece at that time, so the stall whose hold is not yet due is
    /// cleared and the due row raises its own; the next tick on time puts the first reason back
    /// on that stall, raising nothing.
    #[test]
    fn a_tick_with_the_clock_back_clears_a_stall_a_second_row_settles_and_raises_it_again() {
        let (d, act) = store();
        put(&act, "pr:1", OWNED, 2);
        run(&act, t(4));
        let first = open(&act)[0].id;
        put(
            &act,
            "pr:2",
            &format!(r#","next":"owner","replaces":["pr:1"],"by":"{}""#, t(1)),
            4,
        );
        assert_eq!(open(&act)[0].id, first);
        assert_eq!(targets(run(&act, t(2))), vec![(To::Next, None)]);
        assert_eq!(cleared_by(&d), vec![("pr:1".into(), "tick".into())]);
        let s = open(&act);
        assert_eq!(s.len(), 1);
        let second = s[0].id;
        assert_ne!(second, first);
        assert_eq!(
            (s[0].reason.as_str(), holds(&s[0])),
            ("PastDate", vec![hold("PastDate", "pr:2")])
        );
        assert!(run(&act, t(5)).is_empty());
        let s = open(&act);
        assert_eq!(s.len(), 1);
        assert_eq!(
            (s[0].id, s[0].reason.as_str(), holds(&s[0])),
            (
                second,
                "OwnerStopped",
                vec![hold("OwnerStopped", "pr:1"), hold("PastDate", "pr:2")]
            )
        );
    }

    fn holds(s: &Stuck) -> Vec<(String, String)> {
        let mut h: Vec<(String, String)> = s
            .holds
            .iter()
            .map(|(r, k, _)| (r.clone(), k.clone()))
            .collect();
        h.sort();
        h
    }

    fn hold(reason: &str, key: &str) -> (String, String) {
        (reason.to_string(), key.to_string())
    }

    fn stuck_at(act: &Activity, key: &str) -> Option<Timestamp> {
        act.work(key).unwrap().unwrap().stuck_at
    }

    const OWNED: &str = r#","next":"owner","owner":"session:a""#;

    #[test]
    fn the_tick_reads_the_table_it_is_given() {
        use brain::stuck::rules::{Move, Rule};
        let (_d, act) = store();
        let rules: Vec<Rule> = RULES
            .iter()
            .map(|r| Rule {
                moved_by: if r.reason.name() == "SetToMove" {
                    &[Move::Read, Move::Progress, Move::Next, Move::Close]
                } else {
                    r.moved_by
                },
                ..*r
            })
            .collect();
        put(&act, "pr:1", r#","next":"anyone""#, 0);
        tick(&act, &rules, t(6), &|_| None).unwrap();
        assert_eq!(open(&act)[0].recheck_at, Some(t(12)));
        assert_eq!(stuck_at(&act, "pr:1"), Some(t(12)));
    }

    fn to_owner_a() -> Raised {
        Raised {
            id: 0,
            to: To::Owner,
            owner: Some("session:a".into()),
        }
    }

    /// The raises without their ids.
    fn targets(raised: Vec<Raised>) -> Vec<(To, Option<String>)> {
        raised.into_iter().map(|r| (r.to, r.owner)).collect()
    }

    #[test]
    fn a_stopped_owner_is_raised_once_after_its_limit() {
        let (_d, act) = store();
        put(&act, "pr:1", OWNED, 0);
        let raised = run(&act, t(2));
        assert_eq!(targets(raised), targets(vec![to_owner_a()]));
        assert!(run(&act, t(3)).is_empty());
        assert!(run(&act, t(4)).is_empty());
        let s = open(&act);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].reason, "OwnerStopped");
        assert_eq!(holds(&s[0]), vec![hold("OwnerStopped", "pr:1")]);
    }

    #[test]
    fn not_raised_one_second_before_the_limit() {
        let (_d, act) = store();
        put(&act, "pr:1", OWNED, 0);
        assert!(run(&act, t(2) - SignedDuration::from_secs(1)).is_empty());
        assert!(open(&act).is_empty());
    }

    #[test]
    fn a_read_after_the_last_event_moves_stuck_at_forward() {
        let (_d, act) = store();
        put(&act, "pr:1", OWNED, 0);
        assert_eq!(stuck_at(&act, "pr:1"), Some(t(2)));
        let read = |name: &str| (name == "a").then(|| t(1));
        assert!(run_reading(&act, t(2), &read).is_empty());
        assert!(open(&act).is_empty());
        assert_eq!(stuck_at(&act, "pr:1"), Some(t(3)));
    }

    #[test]
    fn a_raised_item_does_not_hold_the_wait_at_zero() {
        let (_d, act) = store();
        put(&act, "pr:1", OWNED, 0);
        run(&act, t(2));
        assert_eq!(stuck_at(&act, "pr:1"), Some(t(4)));
        assert!(act.due_work(t(3)).unwrap().is_empty());
    }

    #[test]
    fn a_need_is_raised_on_its_review_day_and_cleared_by_its_expiry() {
        let (_d, act) = store();
        take(&act, "need:x", need("open", "2026-12-04", "call acme"), 0);
        assert!(run(&act, t(71)).is_empty());
        let raised = run(&act, t(72));
        assert_eq!(targets(raised), vec![(To::Person, None)]);
        assert_eq!(open(&act)[0].reason, "AskedLongAgo");
        let expired = NeedFile {
            closed_by: Some("expired".into()),
            closed_at: Some("2026-12-05".into()),
            ..need("done", "2026-12-04", "call acme")
        };
        take(&act, "need:x", expired, 80);
        assert!(open(&act).is_empty());
    }

    #[test]
    fn a_reopened_need_clears_its_stall_and_raises_again_on_its_new_day() {
        let (_d, act) = store();
        take(&act, "need:x", need("open", "2026-12-04", "call acme"), 0);
        run(&act, t(72));
        assert_eq!(open(&act).len(), 1);
        take(&act, "need:x", need("done", "2026-12-04", "call acme"), 73);
        assert!(open(&act).is_empty());
        take(&act, "need:x", need("open", "2026-12-08", "call acme"), 74);
        assert!(run(&act, t(100)).is_empty());
        assert_eq!(run(&act, t(168)).len(), 1);
        assert_eq!(open(&act)[0].reason, "AskedLongAgo");
    }

    #[test]
    fn a_returning_owner_clears_owner_stopped_at_the_next_recheck() {
        let (_d, act) = store();
        put(&act, "pr:1", OWNED, 0);
        run(&act, t(2));
        assert_eq!(open(&act)[0].recheck_at, Some(t(4)));
        let read = |name: &str| (name == "a").then(|| t(3));
        assert!(run_reading(&act, t(4), &read).is_empty());
        assert!(open(&act).is_empty());
        assert_eq!(stuck_at(&act, "pr:1"), Some(t(5)));
    }

    #[test]
    fn rechecks_double_up_to_the_ceiling() {
        let (_d, act) = store();
        put(&act, "pr:1", OWNED, 0);
        run(&act, t(2));
        let mut at = t(2);
        let h = SignedDuration::from_hours;
        for (n, gap) in [
            h(2),
            h(4),
            h(8),
            h(16),
            h(32),
            h(64),
            h(128),
            CEILING,
            CEILING,
        ]
        .into_iter()
        .enumerate()
        {
            let s = &open(&act)[0];
            assert_eq!(s.recheck_at, Some(at + gap), "recheck {n}");
            assert_eq!(s.rechecks, n as i64);
            at += gap;
            assert!(run(&act, at).is_empty());
        }
        assert_eq!(open(&act).len(), 1);
    }

    /// need:x names #1 (pr:1, its owner stopped) and #2 (pr:2, set to move): one piece at
    /// need:x, raised at hour 6 with both holds.
    fn two_held_through_a_need(act: &Activity) {
        put(act, "pr:1", &format!(r##"{OWNED},"names":["#1"]"##), 0);
        put(act, "pr:2", r##","next":"anyone","names":["#2"]"##, 0);
        take(act, "need:x", need("open", "2026-12-04", "#1 and #2"), 0);
        assert_eq!(run(act, t(6)).len(), 1);
        let s = &open(act)[0];
        assert_eq!(s.anchor, "need:x");
        assert_eq!(s.reason, "OwnerStopped");
        assert_eq!(
            holds(s),
            vec![hold("OwnerStopped", "pr:1"), hold("SetToMove", "pr:2")]
        );
    }

    #[test]
    fn a_split_taking_the_top_hold_keeps_the_next_highest() {
        let (_d, act) = store();
        two_held_through_a_need(&act);
        take(&act, "need:x", need("open", "2026-12-04", "#2 only"), 7);
        let s = open(&act);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].anchor, "need:x");
        assert_eq!(s[0].reason, "SetToMove");
        assert_eq!(s[0].limit, SignedDuration::from_hours(6));
        assert_eq!(holds(&s[0]), vec![hold("SetToMove", "pr:2")]);
        // No hold a read moves is left, so nothing is looked at again.
        assert_eq!((s[0].recheck_at, s[0].rechecks), (None, 0));
    }

    #[test]
    fn a_split_moves_its_holds_to_the_new_piece_once() {
        let (_d, act) = store();
        two_held_through_a_need(&act);
        take(&act, "need:x", need("open", "2026-12-04", "#2 only"), 7);
        assert_eq!(targets(run(&act, t(8))), targets(vec![to_owner_a()]));
        assert!(run(&act, t(9)).is_empty());
        let mut s = open(&act);
        s.sort_by(|a, b| a.anchor.cmp(&b.anchor));
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].anchor, "need:x");
        assert_eq!(holds(&s[0]), vec![hold("SetToMove", "pr:2")]);
        assert_eq!(s[1].anchor, "pr:1");
        assert_eq!(holds(&s[1]), vec![hold("OwnerStopped", "pr:1")]);
    }

    #[test]
    fn a_put_dropping_replaces_clears_replaced() {
        let (_d, act) = store();
        put(&act, "pr:1", r#","next":"owner""#, 0);
        put(&act, "pr:2", r#","next":"owner","replaces":["pr:1"]"#, 0);
        assert_eq!(targets(run(&act, t(24))), vec![(To::Owner, None)]);
        assert_eq!(holds(&open(&act)[0]), vec![hold("Replaced", "pr:1")]);
        put(&act, "pr:2", r#","next":"owner""#, 25);
        assert!(open(&act).is_empty());
    }

    #[test]
    fn closing_the_replacer_clears_replaced() {
        let (_d, act) = store();
        put(&act, "pr:1", r#","next":"owner""#, 0);
        put(&act, "pr:2", r#","next":"owner","replaces":["pr:1"]"#, 0);
        run(&act, t(24));
        assert_eq!(open(&act).len(), 1);
        let closed = parse_item(
            r#"{"key":"pr:2","source":"gh","open":false,"next":"owner","replaces":["pr:1"]}"#,
        )
        .unwrap();
        put_item(&act, &RULES, &closed, "close", t(25)).unwrap();
        assert!(open(&act).is_empty());
    }

    #[test]
    fn a_grown_stall_posts_nothing_new() {
        let (_d, act) = store();
        put(&act, "pr:1", &format!(r#"{OWNED},"by":"{}""#, t(3)), 0);
        assert_eq!(run(&act, t(2)).len(), 1);
        let id = open(&act)[0].id;
        act.mark_stuck_posting(id, Some("lane-a")).unwrap();
        act.mark_stuck_posted(id, t(2)).unwrap();
        assert!(run(&act, t(3)).is_empty());
        let s = &open(&act)[0];
        assert_eq!(s.id, id);
        assert_eq!(s.reason, "OwnerStopped");
        assert_eq!(
            holds(s),
            vec![hold("OwnerStopped", "pr:1"), hold("PastDate", "pr:1")]
        );
        assert_eq!(s.posting.as_deref(), Some("lane-a"));
        assert_eq!(s.posted, Some(t(2)));
    }

    #[test]
    fn a_closed_need_raises_its_tied_item_on_the_next_tick() {
        let (_d, act) = store();
        put(&act, "pr:1", r##","next":"person","names":["#1"]"##, 0);
        take(&act, "need:x", need("open", "2026-12-04", "about #1"), 0);
        assert!(run(&act, t(1)).is_empty());
        let answered = NeedFile {
            closed_at: Some("2026-12-01".into()),
            ..need("done", "2026-12-04", "about #1")
        };
        take(&act, "need:x", answered, 2);
        assert!(stuck_at(&act, "pr:1").is_some_and(|s| s <= t(2)));
        assert_eq!(targets(run(&act, t(2))), vec![(To::Person, None)]);
        let s = &open(&act)[0];
        assert_eq!(s.reason, "AskWent");
        assert_eq!(holds(s), vec![hold("AskWent", "pr:1")]);
    }

    #[test]
    fn a_replacing_item_makes_the_replaced_item_due() {
        let (_d, act) = store();
        put(&act, "pr:1", r#","next":"owner""#, 0);
        assert_eq!(stuck_at(&act, "pr:1"), None);
        put(&act, "pr:2", r#","next":"owner","replaces":["pr:1"]"#, 1);
        assert_eq!(stuck_at(&act, "pr:1"), Some(t(25)));
    }

    #[test]
    fn two_items_one_session_names_are_two_stalls() {
        let (_d, act) = store();
        put(&act, "pr:1", r##","next":"owner","names":["#1"]"##, 0);
        put(&act, "pr:2", r##","next":"owner","names":["#2"]"##, 0);
        on_post(
            &act,
            &RULES,
            "session:a",
            "taking #1 and #2",
            "p0",
            t(0),
            t(0),
            &|_| None,
            SignedDuration::from_hours(2),
        )
        .unwrap();
        let raised = run(&act, t(2));
        assert_eq!(targets(raised), targets(vec![to_owner_a(), to_owner_a()]));
        let mut anchors: Vec<String> = open(&act).into_iter().map(|s| s.anchor).collect();
        anchors.sort();
        assert_eq!(anchors, ["pr:1", "pr:2"]);
    }

    /// What each cleared stall was cleared by, by anchor.
    fn cleared_by(d: &tempfile::TempDir) -> Vec<(String, String)> {
        let db = rusqlite::Connection::open(d.path().join("activity.db")).unwrap();
        let mut st = db
            .prepare("SELECT anchor, cleared_by FROM stuck WHERE cleared IS NOT NULL ORDER BY id")
            .unwrap();
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    /// pr:1 and pr:2 each raised on their own, then joined by pr:2 replacing pr:1 at hour 4;
    /// the stall pr:1 raised.
    fn two_joined(act: &Activity) -> i64 {
        put(act, "pr:1", OWNED, 0);
        put(act, "pr:2", r#","next":"owner","owner":"session:b""#, 1);
        assert_eq!(run(act, t(3)).len(), 2);
        let id = open(act).iter().find(|s| s.anchor == "pr:1").unwrap().id;
        put(
            act,
            "pr:2",
            r#","next":"owner","owner":"session:b","replaces":["pr:1"]"#,
            4,
        );
        id
    }

    #[test]
    fn two_pieces_joining_keep_one_open_stall() {
        let (d, act) = store();
        let id = two_joined(&act);
        let s = open(&act);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].id, id);
        assert_eq!(s[0].anchor, "pr:1");
        assert_eq!(
            holds(&s[0]),
            vec![hold("OwnerStopped", "pr:1"), hold("OwnerStopped", "pr:2")]
        );
        assert_eq!(cleared_by(&d), vec![("pr:2".into(), "joined pr:1".into())]);
    }

    #[test]
    fn a_joined_hold_dropping_keeps_the_stall_its_anchor_raised() {
        let (_d, act) = store();
        let id = two_joined(&act);
        put(
            &act,
            "pr:2",
            &format!(
                r#","next":"owner","owner":"session:b","replaces":["pr:1"],"progress":"{}""#,
                t(5)
            ),
            5,
        );
        let s = open(&act);
        assert_eq!(s.len(), 1);
        assert_eq!((s[0].id, s[0].reason.as_str()), (id, "OwnerStopped"));
        assert_eq!(holds(&s[0]), vec![hold("OwnerStopped", "pr:1")]);
        assert!(run(&act, t(6)).is_empty());
    }

    #[test]
    fn a_stall_joining_a_piece_without_one_takes_its_anchor() {
        let (_d, act) = store();
        put(&act, "pr:1", r#","next":"owner""#, 0);
        put(&act, "pr:2", OWNED, 1);
        assert_eq!(run(&act, t(3)).len(), 1);
        let id = open(&act)[0].id;
        put(&act, "pr:2", &format!(r#"{OWNED},"replaces":["pr:1"]"#), 4);
        let s = open(&act);
        assert_eq!(s.len(), 1);
        assert_eq!((s[0].id, s[0].anchor.as_str()), (id, "pr:1"));
        assert!(run(&act, t(5)).is_empty());
    }

    #[test]
    fn two_reasons_on_one_piece_are_one_stall() {
        let (_d, act) = store();
        put(&act, "pr:1", r#","next":"anyone","owner":"session:a""#, 0);
        assert_eq!(run(&act, t(6)).len(), 1);
        let s = open(&act);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].reason, "OwnerStopped");
        assert_eq!(
            holds(&s[0]),
            vec![hold("OwnerStopped", "pr:1"), hold("SetToMove", "pr:1")]
        );
    }

    #[test]
    fn a_higher_reason_arriving_takes_the_open_stall() {
        let (_d, act) = store();
        put(&act, "pr:1", r#","next":"anyone""#, 0);
        assert_eq!(targets(run(&act, t(6))), vec![(To::Owner, None)]);
        assert_eq!(open(&act)[0].recheck_at, None);
        put(&act, "pr:1", r#","next":"anyone","owner":"session:a""#, 7);
        assert!(run(&act, t(9)).is_empty());
        let s = &open(&act)[0];
        assert_eq!(s.reason, "OwnerStopped");
        assert_eq!(
            holds(s),
            vec![hold("OwnerStopped", "pr:1"), hold("SetToMove", "pr:1")]
        );
        // The owner's return is looked for, as it is when OwnerStopped raises the stall.
        assert_eq!(s.recheck_at, Some(t(11)));
    }

    #[test]
    fn a_joined_read_hold_rechecks_double_from_its_own_limit() {
        let (_d, act) = store();
        put(&act, "pr:1", r#","next":"anyone""#, 0);
        run(&act, t(6));
        put(&act, "pr:1", r#","next":"anyone","owner":"session:a""#, 7);
        run(&act, t(9));
        let top = RULES
            .iter()
            .find(|r| r.reason.name() == "OwnerStopped")
            .unwrap();
        let s = &open(&act)[0];
        assert_eq!(
            (s.raised_to.as_str(), s.action.as_str(), s.limit),
            (
                top.raised_to.name(),
                top.action,
                SignedDuration::from_hours(2)
            )
        );
        run(&act, t(11));
        let s = &open(&act)[0];
        assert_eq!((s.recheck_at, s.rechecks), (Some(t(15)), 1));
    }

    #[test]
    fn a_read_stamped_after_now_moves_nothing() {
        let (_d, act) = store();
        put(&act, "pr:1", OWNED, 0);
        assert_eq!(run_reading(&act, t(2), &|_| Some(t(5))).len(), 1);
        let moves = act.work("pr:1").unwrap().unwrap().moves;
        assert!(moves.iter().all(|(k, _)| k != "Read"), "{moves:?}");
    }

    #[test]
    fn clearing_the_top_reason_raises_the_next_anew() {
        let (_d, act) = store();
        put(&act, "pr:1", r#","next":"anyone""#, 0);
        put(&act, "pr:2", r#","next":"owner","replaces":["pr:1"]"#, 0);
        put(&act, "pr:3", &format!(r#"{OWNED},"replaces":["pr:2"]"#), 0);
        assert_eq!(run(&act, t(6)).len(), 1);
        let s = &open(&act)[0];
        assert_eq!(s.anchor, "pr:1");
        assert_eq!(s.reason, "OwnerStopped");
        assert_eq!(
            holds(s),
            vec![hold("OwnerStopped", "pr:3"), hold("SetToMove", "pr:1")]
        );
        put(
            &act,
            "pr:3",
            &format!(r#"{OWNED},"replaces":["pr:2"],"progress":"{}""#, t(7)),
            7,
        );
        assert!(open(&act).is_empty());
        assert_eq!(targets(run(&act, t(7))), vec![(To::Owner, None)]);
        let s = &open(&act)[0];
        assert_eq!(s.reason, "SetToMove");
        assert_eq!(holds(s), vec![hold("SetToMove", "pr:1")]);
    }

    #[test]
    fn a_moving_event_clears_the_open_stall_and_records_the_wait() {
        let (d, act) = store();
        put(&act, "pr:1", OWNED, 0);
        run(&act, t(2));
        put(
            &act,
            "pr:1",
            &format!(r#"{OWNED},"progress":"{}""#, t(3)),
            3,
        );
        assert!(open(&act).is_empty());
        assert_eq!(cleared_by(&d), vec![("pr:1".into(), "pr:1@3".into())]);
        assert_eq!(
            act.waits("OwnerStopped", "gh", 50).unwrap(),
            vec![SignedDuration::from_hours(3)]
        );
    }

    #[test]
    fn a_tick_before_its_start_raises_nothing() {
        let (_d, act) = store();
        put(
            &act,
            "pr:1",
            &format!(r#","next":"owner","by":"{}""#, t(24)),
            0,
        );
        assert!(run(&act, t(23)).is_empty());
        assert!(open(&act).is_empty());
        assert_eq!(targets(run(&act, t(24))), vec![(To::Next, None)]);
        assert_eq!(open(&act)[0].reason, "PastDate");
    }

    /// Property seed (spec:202-203): `by` moving is a moving event for PastDate even when the
    /// new date has passed too, so the stall clears and the next tick raises it from the new date.
    #[test]
    fn a_date_moved_to_another_passed_date_clears_and_raises_again() {
        let (d, act) = store();
        put(
            &act,
            "pr:1",
            &format!(r#","next":"owner","by":"{}""#, t(1)),
            0,
        );
        run(&act, t(2));
        assert_eq!(open(&act)[0].at, t(2));
        put(
            &act,
            "pr:1",
            &format!(r#","next":"owner","by":"{}""#, t(3)),
            5,
        );
        assert!(open(&act).is_empty());
        assert_eq!(cleared_by(&d), vec![("pr:1".into(), "pr:1@5".into())]);
        assert_eq!(run(&act, t(5)).len(), 1);
        assert_eq!(open(&act)[0].at, t(5));
    }

    fn replaced_by_open(act: &Activity) -> Option<(Timestamp, String)> {
        let row = act.work("pr:0").unwrap().unwrap();
        brain::stuck::eval::facts(act, &brain::stuck::eval::item_of(&row), None)
            .unwrap()
            .replaced
    }

    /// Of two open replacers, the one that replaced it first.
    #[test]
    fn the_earliest_replacer_is_the_one_an_item_waits_on() {
        let (_d, act) = store();
        put(&act, "pr:0", ",\"next\":\"owner\"", 0);
        put(&act, "pr:b", r#","next":"owner","replaces":["pr:0"]"#, 2);
        put(&act, "pr:a", r#","next":"owner","replaces":["pr:0"]"#, 5);
        assert_eq!(replaced_by_open(&act), Some((t(2), "pr:b".into())));
    }

    /// Replacers tied at the same time: the first by key.
    #[test]
    fn replacers_tied_at_once_give_the_first_by_key() {
        let (_d, act) = store();
        put(&act, "pr:0", ",\"next\":\"owner\"", 0);
        put(&act, "pr:b", r#","next":"owner","replaces":["pr:0"]"#, 2);
        put(&act, "pr:a", r#","next":"owner","replaces":["pr:0"]"#, 2);
        assert_eq!(replaced_by_open(&act), Some((t(2), "pr:a".into())));
    }

    fn named_by(act: &Activity, need: &str) -> Vec<(String, String)> {
        act.ties_of(need)
            .unwrap()
            .into_iter()
            .filter(|t| t.kind == "need" && t.key == need)
            .map(|t| (t.other, t.name))
            .collect()
    }

    /// Each tie records the name that tied its own item, not another item's.
    #[test]
    fn a_need_tie_keeps_the_name_that_tied_its_item() {
        let (_d, act) = store();
        put(&act, "pr:1", r#","next":"owner","names":["alpha"]"#, 0);
        put(&act, "pr:2", r#","next":"owner","names":["beta"]"#, 0);
        take(
            &act,
            "need:x",
            need("open", "2026-12-04", "call alpha and beta"),
            1,
        );
        assert_eq!(
            named_by(&act, "need:x"),
            vec![
                ("pr:1".to_string(), "alpha".to_string()),
                ("pr:2".to_string(), "beta".to_string())
            ]
        );
    }

    /// An open item given a name its need's text holds is tied then, not only when it opens.
    #[test]
    fn a_name_added_to_an_open_item_ties_the_need() {
        let (_d, act) = store();
        put(&act, "pr:1", r#","next":"owner""#, 0);
        take(&act, "need:x", need("open", "2026-12-04", "call acme"), 1);
        assert!(named_by(&act, "need:x").is_empty());
        put(&act, "pr:1", r#","next":"owner","names":["acme"]"#, 2);
        assert_eq!(
            named_by(&act, "need:x"),
            vec![("pr:1".to_string(), "acme".to_string())]
        );
    }

    fn read_at(act: &Activity, key: &str) -> Option<Timestamp> {
        act.work(key)
            .unwrap()
            .unwrap()
            .moves
            .into_iter()
            .find(|(k, _)| k == "Read")
            .map(|(_, at)| at)
    }

    /// A reader's stamp moves the Read forward only: an older stamp leaves it.
    #[test]
    fn a_read_stamp_only_moves_the_read_forward() {
        let (_d, act) = store();
        put(&act, "pr:1", OWNED, 0);
        run_reading(&act, t(3), &|_| Some(t(2)));
        assert_eq!(read_at(&act, "pr:1"), Some(t(2)));
        run_reading(&act, t(4), &|_| Some(t(3)));
        assert_eq!(read_at(&act, "pr:1"), Some(t(3)));
        run_reading(&act, t(5), &|_| Some(t(1)));
        assert_eq!(read_at(&act, "pr:1"), Some(t(3)));
    }

    /// A second row of a reason a stall already holds on another key joins it.
    #[test]
    fn a_second_item_of_the_same_reason_joins_the_open_stall() {
        let (_d, act) = store();
        put(
            &act,
            "pr:1",
            r#","next":"owner","owner":"session:a","names":["alpha"]"#,
            0,
        );
        put(
            &act,
            "pr:2",
            r#","next":"owner","owner":"session:a","names":["beta"]"#,
            1,
        );
        take(
            &act,
            "need:x",
            need("open", "2026-12-04", "call alpha and beta"),
            1,
        );
        run(&act, t(2));
        assert_eq!(holds(&open(&act)[0]), vec![hold("OwnerStopped", "pr:1")]);
        run(&act, t(3));
        assert_eq!(
            holds(&open(&act)[0]),
            vec![hold("OwnerStopped", "pr:1"), hold("OwnerStopped", "pr:2")]
        );
    }

    /// A hold that drops while the top reason stays is dropped from the stored stall too.
    #[test]
    fn a_dropped_lower_hold_is_dropped_from_the_stored_stall() {
        let (_d, act) = store();
        put(&act, "pr:1", r#","next":"person","owner":"session:a""#, 0);
        run(&act, t(1));
        run(&act, t(2));
        assert_eq!(
            holds(&open(&act)[0]),
            vec![hold("OwnerStopped", "pr:1"), hold("WaitsOnPerson", "pr:1")]
        );
        put(&act, "pr:1", r#","next":"owner","owner":"session:a""#, 3);
        let s = &open(&act)[0];
        assert_eq!(holds(s), vec![hold("OwnerStopped", "pr:1")]);
        assert_eq!(s.reason, "OwnerStopped");
    }

    /// Puts `key` from `source`, whose OwnerStopped waits have taught a limit of `usually` hours.
    fn put_learned(act: &Activity, key: &str, source: &str, usually: i64, fields: &str, at: i64) {
        for n in 0..20 {
            act.add_wait(
                "OwnerStopped",
                source,
                key,
                &format!("learn{n}"),
                SignedDuration::from_hours(usually),
                t(0),
            )
            .unwrap();
        }
        let item = parse_item(&format!(
            r#"{{"key":"{key}","source":"{source}","open":true{fields}}}"#
        ))
        .unwrap();
        put_item(act, &RULES, &item, &format!("{key}@{at}"), t(at)).unwrap();
    }

    /// A row of the stall's own reason joining it leaves the stall's limit as it was.
    #[test]
    fn a_row_of_the_stalls_reason_joining_keeps_its_limit() {
        let (_d, act) = store();
        put_learned(&act, "pr:1", "gh", 5, OWNED, 0);
        put_learned(
            &act,
            "pr:2",
            "jira",
            9,
            &format!(r#"{OWNED},"replaces":["pr:1"]"#),
            1,
        );
        assert_eq!(run(&act, t(5)).len(), 1);
        assert_eq!(open(&act)[0].limit, SignedDuration::from_hours(5));
        run(&act, t(10));
        let s = &open(&act)[0];
        assert_eq!(
            holds(s),
            vec![hold("OwnerStopped", "pr:1"), hold("OwnerStopped", "pr:2")]
        );
        assert_eq!(s.limit, SignedDuration::from_hours(5));
    }

    /// Two stalls of one reason that come to share a piece keep the limit of the one at the
    /// piece's anchor.
    #[test]
    fn two_stalls_of_one_reason_joining_keep_the_anchors_limit() {
        let (_d, act) = store();
        put_learned(&act, "pr:1", "gh", 5, OWNED, 0);
        put_learned(&act, "pr:2", "jira", 9, OWNED, 1);
        assert_eq!(run(&act, t(10)).len(), 2);
        put(&act, "pr:2", &format!(r#"{OWNED},"replaces":["pr:1"]"#), 11);
        let s = open(&act);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].anchor, "pr:1");
        assert_eq!(s[0].limit, SignedDuration::from_hours(5));
    }

    /// The higher of two joining stalls is the top: when its holds drop in the put that joins
    /// them, the stall clears, and the lower reason is raised again.
    #[test]
    fn a_higher_stall_whose_holds_drop_as_it_joins_clears_the_stall() {
        let (_d, act) = store();
        put(&act, "pr:2", r#","next":"person""#, 0);
        put(&act, "pr:1", OWNED, 1);
        assert_eq!(run(&act, t(4)).len(), 2);
        let progress = format!(r#"{OWNED},"replaces":["pr:2"],"progress":"{}""#, t(5));
        put(&act, "pr:1", &progress, 5);
        assert!(open(&act).is_empty());
        assert_eq!(run(&act, t(6)).len(), 1);
        let s = &open(&act)[0];
        assert_eq!(s.reason, "WaitsOnPerson");
        assert_eq!(holds(s), vec![hold("WaitsOnPerson", "pr:2")]);
    }

    /// A row not yet due waits for its own due, not for the recheck of a stall on its piece.
    #[test]
    fn a_row_not_held_is_not_looked_at_when_its_pieces_stall_is() {
        let (_d, act) = store();
        put(&act, "pr:1", OWNED, 0);
        assert_eq!(run(&act, t(2)).len(), 1);
        assert_eq!(open(&act)[0].recheck_at, Some(t(4)));
        put(
            &act,
            "pr:2",
            r#","next":"owner","owner":"session:b","replaces":["pr:1"]"#,
            3,
        );
        assert_eq!(stuck_at(&act, "pr:1"), Some(t(4)));
        assert_eq!(stuck_at(&act, "pr:2"), Some(t(5)));
    }

    fn need_naming_at(act: &Activity, key: &str) -> Option<Timestamp> {
        act.work(key)
            .unwrap()
            .unwrap()
            .moves
            .into_iter()
            .find(|(k, _)| k == "NeedNaming")
            .map(|(_, at)| at)
    }

    /// Only a first open or a reopen names a need's items again; a re-assert does not.
    #[test]
    fn a_need_asserted_again_does_not_name_its_items_again() {
        let (_d, act) = store();
        put(&act, "pr:1", r#","next":"owner","names":["acme"]"#, 0);
        take(&act, "need:x", need("open", "2026-12-04", "call acme"), 1);
        assert_eq!(need_naming_at(&act, "pr:1"), Some(t(1)));
        take(&act, "need:x", need("open", "2026-12-06", "call acme"), 5);
        assert_eq!(need_naming_at(&act, "pr:1"), Some(t(1)));
    }

    /// A need whose text alone changes moves nothing: its stall stays.
    #[test]
    fn a_need_with_only_its_text_changed_keeps_its_stall() {
        let (_d, act) = store();
        take(&act, "need:x", need("open", "2026-12-04", "call acme"), 0);
        run(&act, t(72));
        assert_eq!(open(&act).len(), 1);
        take(
            &act,
            "need:x",
            need("open", "2026-12-04", "call acme today"),
            73,
        );
        assert_eq!(open(&act).len(), 1);
        let moves = act.work("need:x").unwrap().unwrap().moves;
        assert!(moves.iter().all(|(k, _)| k != "By"), "{moves:?}");
    }

    /// The same for a need's review day (spec:202-203).
    #[test]
    fn a_review_day_moved_to_another_passed_day_clears_and_raises_again() {
        let (d, act) = store();
        take(&act, "need:x", need("open", "2026-12-02", "call acme"), 0);
        run(&act, t(30));
        assert_eq!(open(&act)[0].at, t(30));
        take(&act, "need:x", need("open", "2026-12-03", "call acme"), 60);
        assert!(open(&act).is_empty());
        assert_eq!(cleared_by(&d), vec![("need:x".into(), "need:x@60".into())]);
        assert_eq!(run(&act, t(60)).len(), 1);
        assert_eq!(open(&act)[0].at, t(60));
    }

    #[test]
    fn each_target_reaches_its_raise() {
        let a = || Some("session:a".to_string());
        let past = format!(r#","owner":"session:a","by":"{}""#, t(0));
        let cases: [(String, i64, To, Option<String>); 8] = [
            (OWNED.to_string(), 2, To::Owner, a()),
            (r#","next":"person""#.to_string(), 1, To::Person, None),
            (format!(r#","next":"owner"{past}"#), 0, To::Next, a()),
            (format!(r#","next":"anyone"{past}"#), 0, To::Next, a()),
            (format!(r#","next":"person"{past}"#), 0, To::Next, None),
            (format!(r#","next":"acme"{past}"#), 0, To::Next, None),
            (
                r#","next":"anyone","owner":"acme""#.to_string(),
                6,
                To::Owner,
                None,
            ),
            (
                r#","next":"anyone","owner":"person""#.to_string(),
                6,
                To::Owner,
                None,
            ),
        ];
        for (fields, hour, to, owner) in cases {
            let (_d, act) = store();
            put(&act, "pr:1", &fields, 0);
            assert_eq!(targets(run(&act, t(hour))), vec![(to, owner)], "{fields}");
        }
    }
}

/// A need naming an item moves it under every row that held before the need was tied: the wait
/// ends at the ask, so it is recorded (plan 1a D20).
#[test]
fn a_need_naming_an_item_records_its_wait_under_waits_on_person() {
    let h = home();
    put(
        &h,
        NOW,
        r#"{"key":"quote:acme-42","source":"crm","open":true,"next":"person","names":["acme-42"]}"#,
    );
    let dir = h.vault.path().join("needs");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("sign.md"),
        "---\ntitle: chase the acme-42 signature\nsaid: 2026-12-01\nstatus: open\n---\n",
    )
    .unwrap();
    saw(&h, "2026-12-01T02:00:00Z", &["needs/sign.md"]);
    assert_eq!(
        waits(&h, "WaitsOnPerson", "crm"),
        [jiff::SignedDuration::from_hours(2)]
    );
}
