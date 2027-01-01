//! Slips: asks posted for someone who was never shown them, raised by `brain slips tick` and the
//! daemon. The fixture: two asks for ana posted two minutes apart into lane-bo, a room ana does
//! not read, half an hour after ana last read.

use std::fs;

#[cfg(unix)]
use brain_index::activity::Activity;
use serde_json::json;

use super::mcp::Mcp;
use super::{Home, texts_in};

const ANA_READ: &str = "2026-12-06T04:44:29Z";
const FIRST: &str = "2026-12-06T05:13:42Z";
const SECOND: &str = "2026-12-06T05:14:59Z";
/// Before the asks, so `slips_since` sits before them.
const START: &str = "2026-12-06T04:52:36Z";

fn home() -> Home {
    let h = Home::new();
    h.init();
    h
}

/// Slips go to `room` rather than the asker's home.
fn slips_room(h: &Home, room: &str) {
    let path = h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    fs::write(
        &path,
        format!("{config}\n[rooms]\nunread_asks = \"{room}\"\n"),
    )
    .unwrap();
}

fn at(h: &Home, now: &str, args: &[&str]) -> String {
    let mut all = vec!["--now", now];
    all.extend_from_slice(args);
    h.run(&all)
}

/// `reader` reads `room`, which holds a post so its folder is there.
fn reads(h: &Home, room: &str, reader: &str, now: &str) {
    at(
        h,
        now,
        &["room", "post", "--room", room, "--as", reader, "up"],
    );
    at(h, now, &["room", "new", "--room", room, "--as", reader]);
}

fn ask(h: &Home, now: &str, text: &str) -> String {
    at(
        h,
        now,
        &[
            "room",
            "post",
            "--room",
            "lane-bo",
            "--as",
            "bo [c4e2a9]",
            text,
        ],
    )
}

fn tick(h: &Home, now: &str) -> String {
    at(h, now, &["unread-asks", "tick"])
}

/// The posts in `room`, as text, oldest first.
fn posts(h: &Home, room: &str) -> Vec<String> {
    texts_in(&h.vault.path().join("rooms").join(room))
}

fn slips_in(h: &Home, room: &str) -> Vec<String> {
    posts(h, room)
        .into_iter()
        .filter(|p| p.contains("slip_of: "))
        .collect()
}

/// Puts every posted slip back to where a crash after posting it in `room`, and before marking it,
/// leaves it; returns how many.
fn cut_before_marking(db: &rusqlite::Connection, room: &str) -> usize {
    let cut = "UPDATE slips SET state = 'posting', posting = ?1, posted = NULL";
    db.execute(cut, [room]).unwrap()
}

/// The case: ana reads lane-ana, and bo asks ana twice in lane-bo, each copied to lane-ana.
fn two_asks(h: &Home) {
    tick(h, START);
    reads(h, "lane-ana", "ana", ANA_READ);
    let first = ask(h, FIRST, "For ana, from bo: the export is in.");
    assert!(first.contains("copied to lane-ana"), "{first}");
    let second = ask(
        h,
        SECOND,
        "For ana, from bo: next job, the spring catalogue laid out for print.",
    );
    assert!(second.contains("copied to lane-ana"), "{second}");
}

#[test]
fn two_unshown_asks_raise_two_slips_after_two_hours() {
    let h = home();
    slips_room(&h, "slips-inbox");
    two_asks(&h);
    assert_eq!(
        tick(&h, "2026-12-06T06:52:36Z").trim(),
        "0 unread asks posted"
    );
    assert_eq!(
        tick(&h, "2026-12-06T07:24:36Z").trim(),
        "2 unread asks posted"
    );
    let slips = slips_in(&h, "slips-inbox");
    assert_eq!(slips.len(), 2, "{slips:?}");
    for s in &slips {
        assert!(s.contains("author: brain"), "{s}");
        assert!(s.contains("owes: ana"), "{s}");
        assert!(
            s.contains("Unread ask: bo [c4e2a9] asked ana in lane-bo at 2026-12-06T05:1"),
            "{s}"
        );
        assert!(s.contains("and ana has not seen it yet."), "{s}");
        assert!(s.contains("Post: rooms/lane-bo/"), "{s}");
    }
    assert!(slips[1].contains("the spring catalogue laid out for print. Post:"));
}

#[test]
fn a_slip_is_posted_once_across_two_ticks_and_a_crash() {
    let h = home();
    slips_room(&h, "slips-inbox");
    two_asks(&h);
    tick(&h, "2026-12-06T07:24:36Z");
    assert_eq!(
        tick(&h, "2026-12-06T07:34:36Z").trim(),
        "0 unread asks posted"
    );
    assert_eq!(slips_in(&h, "slips-inbox").len(), 2);
    // A crash after posting and before marking leaves the rows unposted.
    let db = rusqlite::Connection::open(h.home.path().join("data/brain.db")).unwrap();
    assert_eq!(cut_before_marking(&db, "slips-inbox"), 2);
    assert_eq!(
        tick(&h, "2026-12-06T07:44:36Z").trim(),
        "0 unread asks posted"
    );
    assert_eq!(slips_in(&h, "slips-inbox").len(), 2);
    let unmarked: i64 = db
        .query_row("SELECT count(*) FROM slips WHERE posted IS NULL", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(unmarked, 0, "a post already there marks its row");
}

#[test]
fn asks_before_the_first_tick_are_never_raised() {
    let h = home();
    slips_room(&h, "slips-inbox");
    reads(&h, "lane-ana", "ana", ANA_READ);
    ask(&h, FIRST, "For ana, from bo: the export is in.");
    ask(&h, SECOND, "For ana: one more.");
    assert_eq!(
        tick(&h, "2026-12-06T07:52:36Z").trim(),
        "0 unread asks posted"
    );
    // Ana moves on to another room, and bo asks again.
    reads(&h, "elsewhere", "ana", "2026-12-06T07:57:36Z");
    let later = ask(&h, "2026-12-06T08:02:36Z", "For ana: a later ask.");
    assert!(later.contains("copied to elsewhere"), "{later}");
    assert_eq!(
        tick(&h, "2026-12-06T10:12:36Z").trim(),
        "1 unread ask posted"
    );
    let slips = slips_in(&h, "slips-inbox");
    assert_eq!(slips.len(), 1);
    assert!(slips[0].contains("For ana: a later ask."), "{}", slips[0]);
}

#[test]
fn with_no_slips_room_a_slip_goes_to_the_askers_room() {
    let h = home();
    tick(&h, START);
    reads(&h, "lane-ana", "ana", ANA_READ);
    reads(&h, "bo-home", "bo [c4e2a9]", "2026-12-06T05:02:36Z");
    ask(&h, FIRST, "For ana, from bo: the export is in.");
    assert_eq!(
        tick(&h, "2026-12-06T07:24:36Z").trim(),
        "1 unread ask posted"
    );
    assert_eq!(slips_in(&h, "bo-home").len(), 1);
    assert!(slips_in(&h, "lane-bo").is_empty());
}

#[test]
fn with_no_room_for_the_asker_a_slip_goes_to_the_asks_room() {
    let h = home();
    tick(&h, START);
    reads(&h, "lane-ana", "ana", ANA_READ);
    ask(&h, FIRST, "For ana, from bo: the export is in.");
    assert_eq!(
        tick(&h, "2026-12-06T07:24:36Z").trim(),
        "1 unread ask posted"
    );
    assert_eq!(slips_in(&h, "lane-bo").len(), 1);
}

#[test]
fn at_most_ten_slips_a_tick() {
    let h = home();
    slips_room(&h, "slips-inbox");
    tick(&h, START);
    reads(&h, "lane-ana", "ana", ANA_READ);
    for i in 0..12 {
        ask(
            &h,
            &format!("2026-12-06T05:21:{i:02}Z"),
            &format!("For ana: ask {i}."),
        );
    }
    assert_eq!(
        tick(&h, "2026-12-06T07:24:36Z").trim(),
        "10 unread asks posted"
    );
    assert_eq!(
        tick(&h, "2026-12-06T07:34:36Z").trim(),
        "2 unread asks posted"
    );
    assert_eq!(slips_in(&h, "slips-inbox").len(), 12);
}

#[test]
fn a_slips_room_that_is_no_room_name_is_said_and_stops_nothing_else() {
    for name in ["Slips", "../.."] {
        let h = home();
        slips_room(&h, name);
        two_asks(&h);
        let status = h.run(&["status"]);
        assert!(
            status.contains(&format!("[rooms] unread_asks = \"{name}\" is no room name")),
            "{status}"
        );
        let out = h
            .brain()
            .args(["--now", "2026-12-06T07:32:00Z", "unread-asks", "tick"])
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "0 unread asks posted"
        );
        // Said once by status, not once a slip a tick.
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!err.contains("not posted"), "{err}");
    }
}

#[test]
fn a_slip_held_back_by_the_cap_and_shown_since_is_not_posted() {
    let h = home();
    slips_room(&h, "slips-inbox");
    tick(&h, START);
    reads(&h, "lane-ana", "ana", ANA_READ);
    for i in 0..12 {
        ask(
            &h,
            &format!("2026-12-06T05:21:{i:02}Z"),
            &format!("For ana: ask {i}."),
        );
    }
    assert_eq!(
        tick(&h, "2026-12-06T07:32:00Z").trim(),
        "10 unread asks posted"
    );
    at(
        &h,
        "2026-12-06T07:35:00Z",
        &["room", "new", "--room", "lane-ana", "--as", "ana"],
    );
    assert_eq!(
        tick(&h, "2026-12-06T07:42:00Z").trim(),
        "0 unread asks posted"
    );
}

#[test]
fn a_reported_slip_does_not_stop_the_daemons() {
    let h = home();
    slips_room(&h, "slips-inbox");
    tick(&h, START);
    reads(&h, "lane-ana", "ana", ANA_READ);
    let rel = ask(&h, FIRST, "For ana, from bo: the export is in.");
    let rel = rel.lines().next().unwrap();
    let said = at(
        &h,
        "2026-12-06T05:52:36Z",
        &[
            "unread-asks",
            "report",
            "--room",
            "lane-bo",
            "--post",
            rel,
            "--owes",
            "ana",
            "--what",
            "no word yet",
        ],
    );
    assert_eq!(said.trim(), "unread ask 1");
    assert_eq!(
        tick(&h, "2026-12-06T07:24:36Z").trim(),
        "1 unread ask posted"
    );
    let listed = h.run(&["unread-asks"]);
    let lines: Vec<&str> = listed.lines().collect();
    assert_eq!(lines.len(), 2, "{listed}");
    assert!(
        lines[0].contains("unshown  bo [c4e2a9] asked ana in lane-bo"),
        "{listed}"
    );
    assert!(lines[1].contains("reported (cli)"), "{listed}");
    assert!(lines[1].contains("no word yet"), "{listed}");
}

#[test]
fn a_shadow_slip_is_listed_and_never_posted() {
    let h = home();
    slips_room(&h, "slips-inbox");
    two_asks(&h);
    at(
        &h,
        "2026-12-06T05:22:36Z",
        &["room", "new", "--room", "lane-ana", "--as", "ana"],
    );
    assert_eq!(
        tick(&h, "2026-12-06T17:52:36Z").trim(),
        "0 unread asks posted"
    );
    assert!(slips_in(&h, "slips-inbox").is_empty());
    let listed = h.run(&["unread-asks"]);
    assert_eq!(
        listed.matches("unanswered (shadow, not posted)").count(),
        2,
        "{listed}"
    );
}

#[test]
fn slip_cases_into_a_file_add_each_once() {
    let h = home();
    slips_room(&h, "slips-inbox");
    two_asks(&h);
    tick(&h, "2026-12-06T07:24:36Z");
    let file = h.user.path().join("slips.jsonl");
    let into = file.to_str().unwrap();
    assert_eq!(
        h.run(&["unread-asks", "cases", "--into", into]).trim(),
        format!("added 2 cases to {into}")
    );
    assert_eq!(
        h.run(&["unread-asks", "cases", "--into", into]).trim(),
        format!("added 0 cases to {into}")
    );
    let text = fs::read_to_string(&file).unwrap();
    let cases: Vec<serde_json::Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(cases.len(), 2);
    let first = &cases[0];
    assert_eq!(first["kind"], "unshown");
    assert_eq!(first["owes"], "ana");
    assert_eq!(first["ask"]["room"], "lane-bo");
    assert_eq!(first["ask"]["author"], "bo [c4e2a9]");
    assert_eq!(first["ask"]["title"], "For ana, from bo: the export is in.");
    assert_eq!(first["copies"][0]["room"], "lane-ana");
    assert_eq!(first["readers"][0]["room"], "lane-ana");
    assert_eq!(first["readers"][0]["last"], ANA_READ);
    // The second ask came after the first, in its room.
    let later = first["later"].as_array().unwrap();
    assert!(
        later.iter().any(|p| p["title"]
            == "For ana, from bo: next job, the spring catalogue laid out for print."),
        "{later:?}"
    );
    assert!(first["slip"].as_str().unwrap().ends_with("/1"), "{first}");
}

#[test]
fn a_slip_posted_before_a_crash_is_not_posted_again_after_its_asker_moves() {
    let h = home();
    tick(&h, START);
    reads(&h, "lane-ana", "ana", ANA_READ);
    reads(&h, "bo-home", "bo [c4e2a9]", "2026-12-06T05:02:36Z");
    ask(&h, FIRST, "For ana, from bo: the export is in.");
    assert_eq!(
        tick(&h, "2026-12-06T07:24:36Z").trim(),
        "1 unread ask posted"
    );
    let db = rusqlite::Connection::open(h.home.path().join("data/brain.db")).unwrap();
    assert_eq!(cut_before_marking(&db, "bo-home"), 1);
    // Bo now reads another room, which would be the slips room for a slip not yet posted.
    reads(&h, "bo-two", "bo [c4e2a9]", "2026-12-06T07:27:36Z");
    assert_eq!(
        tick(&h, "2026-12-06T07:34:36Z").trim(),
        "0 unread asks posted"
    );
    assert_eq!(slips_in(&h, "bo-home").len(), 1);
    assert!(slips_in(&h, "bo-two").is_empty());
}

#[test]
fn a_slip_posted_in_the_ask_room_before_a_crash_is_not_posted_again() {
    let h = home();
    tick(&h, START);
    reads(&h, "lane-ana", "ana", ANA_READ);
    // Bo reads no room, so the slip goes to the room it asked in.
    ask(&h, FIRST, "For ana, from bo: the export is in.");
    assert_eq!(
        tick(&h, "2026-12-06T07:24:36Z").trim(),
        "1 unread ask posted"
    );
    let db = rusqlite::Connection::open(h.home.path().join("data/brain.db")).unwrap();
    let asked_in: String = db
        .query_row("SELECT room FROM slips", [], |r| r.get(0))
        .unwrap();
    assert_eq!(cut_before_marking(&db, &asked_in), 1);
    assert_eq!(
        tick(&h, "2026-12-06T07:34:36Z").trim(),
        "0 unread asks posted"
    );
    assert_eq!(slips_in(&h, "lane-bo").len(), 1);
}

#[test]
fn a_slip_never_makes_the_askers_removed_room_again() {
    let h = home();
    tick(&h, START);
    reads(&h, "lane-ana", "ana", ANA_READ);
    reads(&h, "bo-home", "bo [c4e2a9]", "2026-12-06T05:02:36Z");
    ask(&h, FIRST, "For ana, from bo: the export is in.");
    let gone = h.vault.path().join("rooms/bo-home");
    fs::remove_dir_all(&gone).unwrap();
    assert_eq!(
        tick(&h, "2026-12-06T07:24:36Z").trim(),
        "1 unread ask posted"
    );
    assert!(!gone.exists(), "the slip made bo-home again");
    assert_eq!(slips_in(&h, "lane-bo").len(), 1);
}

/// A room that cannot be read costs its own asks, never every slip.
#[cfg(unix)]
#[test]
fn one_unreadable_room_stops_no_other_slip() {
    use std::os::unix::fs::PermissionsExt;
    let h = home();
    two_asks(&h);
    reads(&h, "lane-shut", "cy", ANA_READ);
    let shut = h.vault.path().join("rooms/lane-shut");
    fs::set_permissions(&shut, fs::Permissions::from_mode(0o000)).unwrap();
    let out = h
        .brain()
        .args(["--now", "2026-12-06T07:24:36Z", "unread-asks", "tick"])
        .output()
        .unwrap();
    fs::set_permissions(&shut, fs::Permissions::from_mode(0o700)).unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        said.trim(),
        "2 unread asks posted",
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Makes `room` unlistable and unwritable until the returned guard drops.
#[cfg(unix)]
fn shut(h: &Home, room: &str) -> impl Drop + use<> {
    use std::os::unix::fs::PermissionsExt;
    struct Open(std::path::PathBuf);
    impl Drop for Open {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
        }
    }
    let dir = h.vault.path().join("rooms").join(room);
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o000)).unwrap();
    Open(dir)
}

/// A room the asker once read and the tick cannot look in holds up no slip.
#[cfg(unix)]
#[test]
fn an_unreadable_room_of_the_askers_holds_up_no_slip() {
    let h = home();
    slips_room(&h, "slips-inbox");
    reads(&h, "bo-old", "bo [c4e2a9]", ANA_READ);
    two_asks(&h);
    let _shut = shut(&h, "bo-old");
    assert_eq!(
        tick(&h, "2026-12-06T07:24:36Z").trim(),
        "2 unread asks posted"
    );
}

/// Slips that cannot be posted take none of the tick's posts from the ones that can.
#[cfg(unix)]
#[test]
fn slips_that_fail_to_post_use_up_no_cap() {
    let h = home();
    tick(&h, START);
    reads(&h, "bo-home", "bo [c4e2a9]", ANA_READ);
    reads(&h, "cy-home", "cy", ANA_READ);
    reads(&h, "lane-ana", "ana", ANA_READ);
    for i in 0..10 {
        ask(&h, FIRST, &format!("For ana: export {i}."));
    }
    at(
        &h,
        SECOND,
        &[
            "room",
            "post",
            "--room",
            "lane-cy",
            "--as",
            "cy",
            "For ana: the proofs.",
        ],
    );
    let _shut = shut(&h, "bo-home");
    assert_eq!(
        tick(&h, "2026-12-06T07:24:36Z").trim(),
        "1 unread ask posted"
    );
}

/// Each unread ask is listed with where its post stands.
#[test]
fn the_list_says_the_state_of_each() {
    let h = home();
    slips_room(&h, "slips-inbox");
    tick(&h, START);
    reads(&h, "lane-ana", "ana", ANA_READ);
    let said = ask(&h, FIRST, "For ana, from bo: the export is in.");
    let rel = said.lines().next().unwrap();
    ask(&h, SECOND, "For ana, from bo: next job, the catalogue.");
    let report = [
        "unread-asks",
        "report",
        "--room",
        "lane-bo",
        "--owes",
        "ana",
    ];
    at(&h, SECOND, &[&report[..], &["--post", rel]].concat());
    tick(&h, "2026-12-06T07:24:36Z");
    let db = rusqlite::Connection::open(h.home.path().join("data/brain.db")).unwrap();
    for (state, posting, posted) in [
        ("posted", None, Some(START)),
        ("posting", Some("slips-inbox"), None),
        ("pending", None, None),
    ] {
        db.execute(
            "UPDATE slips SET state = ?1, posting = ?2, posted = ?3 WHERE kind = 'unshown'",
            (state, posting, posted),
        )
        .unwrap();
        let listed = h.run(&["unread-asks"]);
        let said = format!("  {state}  unshown  bo [c4e2a9] asked ana");
        assert_eq!(listed.matches(&said).count(), 2, "{listed}");
        assert!(listed.contains("  kept  reported (cli)  bo"), "{listed}");
        let rows = h.json(&["unread-asks", "--json"]);
        for row in rows.as_array().unwrap() {
            let kept = row["kind"] == "reported";
            assert_eq!(row["state"], if kept { "kept" } else { state }, "{row}");
        }
    }
}

/// Two slips a crash cut while they were being posted to slips-inbox, which nothing can read now.
#[cfg(unix)]
fn cut_in_a_shut_room(h: &Home) -> impl Drop + use<> {
    slips_room(h, "slips-inbox");
    two_asks(h);
    reads(h, "slips-inbox", "cy", SECOND);
    let shut = shut(h, "slips-inbox");
    // Neither can be written, so both are kept and wait.
    assert_eq!(
        tick(h, "2026-12-06T07:24:36Z").trim(),
        "0 unread asks posted"
    );
    let activity = Activity::open(&h.home.path().join("data")).unwrap();
    for slip in activity.unposted_slips().unwrap() {
        (activity.mark_slip_posting(slip.id, Some("slips-inbox"))).unwrap();
    }
    shut
}

/// The state of each unread ask, as `brain unread-asks --json` lists them.
#[cfg(unix)]
fn states(h: &Home) -> Vec<String> {
    let listed = h.json(&["unread-asks", "--json"]);
    let rows = listed.as_array().unwrap().iter();
    rows.map(|r| r["state"].as_str().unwrap().to_string())
        .collect()
}

/// The hold ends with the week an ask is looked for, never with a state that ends the slip.
#[cfg(unix)]
#[test]
fn a_slip_in_an_unreadable_room_is_held_not_failed() {
    let h = home();
    let shut = cut_in_a_shut_room(&h);
    for n in 1..=6 {
        tick(&h, &format!("2026-12-06T08:0{n}:00Z"));
        assert_eq!(states(&h), ["posting", "posting"], "tick {n}");
    }
    let db = rusqlite::Connection::open(h.home.path().join("data/brain.db")).unwrap();
    assert!(db.execute("UPDATE slips SET state = 'failed'", []).is_err());
    // The room reads again, a week too late.
    drop(shut);
    assert_eq!(
        tick(&h, "2026-12-13T05:15:36Z").trim(),
        "0 unread asks posted"
    );
    assert!(slips_in(&h, "slips-inbox").is_empty());
}

/// A room that reads again while its asks are still looked for takes its slips.
#[cfg(unix)]
#[test]
fn a_slip_whose_room_reads_again_in_time_is_posted() {
    let h = home();
    let shut = cut_in_a_shut_room(&h);
    for n in 1..=6 {
        tick(&h, &format!("2026-12-06T08:0{n}:00Z"));
    }
    drop(shut);
    assert_eq!(
        tick(&h, "2026-12-06T08:07:00Z").trim(),
        "2 unread asks posted"
    );
    assert_eq!(slips_in(&h, "slips-inbox").len(), 2);
    assert_eq!(states(&h), ["posted", "posted"]);
}

#[cfg(unix)]
#[test]
fn cases_pass_over_a_room_they_cannot_read() {
    let h = home();
    reads(&h, "lane-shut", "cy", ANA_READ);
    two_asks(&h);
    tick(&h, "2026-12-06T07:24:36Z");
    let _shut = shut(&h, "lane-shut");
    assert_eq!(h.run(&["unread-asks", "cases"]).lines().count(), 2);
}

/// A titled ask is replayed from its first line, which the title does not hold.
#[test]
fn a_case_holds_the_asks_first_line() {
    let h = home();
    tick(&h, START);
    reads(&h, "lane-ana", "ana", ANA_READ);
    at(
        &h,
        FIRST,
        &[
            "room",
            "post",
            "--room",
            "lane-bo",
            "--as",
            "bo",
            "--title",
            "Export ready",
            "For ana: the export is in.\nThe rest.",
        ],
    );
    tick(&h, "2026-12-06T07:24:36Z");
    let case: serde_json::Value =
        serde_json::from_str(h.run(&["unread-asks", "cases"]).trim()).unwrap();
    assert_eq!(case["ask"]["first"], "For ana: the export is in.");
    assert_eq!(case["copies"][0]["first"], "For ana: the export is in.");
}

#[test]
fn a_report_owed_by_no_name_is_refused() {
    let h = home();
    tick(&h, START);
    let said = ask(&h, FIRST, "For ana: the export is in.");
    let rel = said.lines().next().unwrap();
    let out = h
        .brain()
        .args([
            "slips", "report", "--room", "lane-bo", "--post", rel, "--owes", "(x)",
        ])
        .output()
        .unwrap();
    assert!(
        !out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(!h.run(&["unread-asks"]).contains("reported"));
}

/// ana is shown both copies in lane-ana, where brain delivered them.
fn shown_both(h: &Home) {
    two_asks(h);
    at(
        h,
        "2026-12-06T05:22:36Z",
        &["room", "new", "--room", "lane-ana", "--as", "ana"],
    );
    assert_eq!(
        tick(h, "2026-12-06T07:24:36Z").trim(),
        "0 unread asks posted"
    );
}

#[test]
fn an_ask_shown_in_a_room_since_removed_stays_shown() {
    let h = home();
    shown_both(&h);
    fs::remove_dir_all(h.vault.path().join("rooms/lane-ana")).unwrap();
    assert_eq!(
        tick(&h, "2026-12-06T07:34:36Z").trim(),
        "0 unread asks posted"
    );
}

#[cfg(unix)]
#[test]
fn an_ask_shown_in_a_room_now_unreadable_stays_shown() {
    let h = home();
    shown_both(&h);
    let _shut = shut(&h, "lane-ana");
    assert_eq!(
        tick(&h, "2026-12-06T07:34:36Z").trim(),
        "0 unread asks posted"
    );
}

/// The room a slip went to before a crash cannot be looked in, so brain waits rather than post
/// it twice.
#[cfg(unix)]
#[test]
fn a_slip_that_may_be_posted_already_waits_for_its_room() {
    let h = home();
    tick(&h, START);
    reads(&h, "lane-ana", "ana", ANA_READ);
    reads(&h, "bo-home", "bo [c4e2a9]", "2026-12-06T05:02:36Z");
    ask(&h, FIRST, "For ana, from bo: the export is in.");
    assert_eq!(
        tick(&h, "2026-12-06T07:24:36Z").trim(),
        "1 unread ask posted"
    );
    let db = rusqlite::Connection::open(h.home.path().join("data/brain.db")).unwrap();
    assert_eq!(cut_before_marking(&db, "bo-home"), 1);
    reads(&h, "bo-two", "bo [c4e2a9]", "2026-12-06T07:27:36Z");
    let held = shut(&h, "bo-home");
    assert_eq!(
        tick(&h, "2026-12-06T07:34:36Z").trim(),
        "0 unread asks posted"
    );
    assert!(slips_in(&h, "bo-two").is_empty());
    drop(held);
    assert_eq!(
        tick(&h, "2026-12-06T07:44:36Z").trim(),
        "0 unread asks posted"
    );
    assert_eq!(slips_in(&h, "bo-home").len(), 1);
}

/// A case is folded once, so one whose ask cannot be read waits for a run that can read it.
#[cfg(unix)]
#[test]
fn a_case_waits_for_its_asks_room() {
    let h = home();
    two_asks(&h);
    tick(&h, "2026-12-06T07:24:36Z");
    let held = shut(&h, "lane-bo");
    assert_eq!(h.run(&["unread-asks", "cases"]), "");
    drop(held);
    assert_eq!(h.run(&["unread-asks", "cases"]).lines().count(), 2);
}

/// Nothing was written where the write failed, so the slip goes where it belongs now.
#[test]
fn a_slip_whose_write_failed_follows_a_corrected_config() {
    let h = home();
    slips_room(&h, "inbox");
    two_asks(&h);
    fs::write(h.vault.path().join("rooms/inbox"), "not a room").unwrap();
    assert_eq!(
        tick(&h, "2026-12-06T07:24:36Z").trim(),
        "0 unread asks posted"
    );
    let path = h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    let fixed = config.replace("unread_asks = \"inbox\"", "unread_asks = \"good\"");
    fs::write(&path, fixed).unwrap();
    assert_eq!(
        tick(&h, "2026-12-06T07:34:36Z").trim(),
        "2 unread asks posted"
    );
    assert_eq!(slips_in(&h, "good").len(), 2);
}

/// A crash can only be told apart from a slip never posted if the room is kept first.
#[test]
fn no_slip_is_written_before_its_room_is_kept() {
    let h = home();
    slips_room(&h, "slips-inbox");
    two_asks(&h);
    let db = rusqlite::Connection::open(h.home.path().join("data/brain.db")).unwrap();
    db.execute_batch(
        "CREATE TRIGGER no_mark BEFORE UPDATE OF posting ON slips
         BEGIN SELECT RAISE(ABORT, 'no mark'); END",
    )
    .unwrap();
    assert_eq!(
        tick(&h, "2026-12-06T07:24:36Z").trim(),
        "0 unread asks posted"
    );
    assert!(slips_in(&h, "slips-inbox").is_empty());
}

/// An ask file that cannot be read, in a room that lists, holds its case back too.
#[cfg(unix)]
#[test]
fn a_case_waits_for_its_asks_file() {
    use std::os::unix::fs::PermissionsExt;
    let h = home();
    two_asks(&h);
    tick(&h, "2026-12-06T07:24:36Z");
    let mode = |m| {
        for entry in fs::read_dir(h.vault.path().join("rooms/lane-bo")).unwrap() {
            fs::set_permissions(entry.unwrap().path(), fs::Permissions::from_mode(m)).unwrap();
        }
    };
    mode(0o000);
    assert_eq!(h.run(&["unread-asks", "cases"]), "");
    mode(0o644);
    assert_eq!(h.run(&["unread-asks", "cases"]).lines().count(), 2);
}

/// A read that kept no row, as one by an older brain: seen shown on a tick before the ask was
/// due, and remembered, so what happens to the copy afterwards says nothing.
#[test]
fn a_copy_deleted_after_it_was_shown_raises_no_slip() {
    let h = home();
    two_asks(&h);
    at(
        &h,
        "2026-12-06T05:22:36Z",
        &["room", "new", "--room", "lane-ana", "--as", "ana"],
    );
    let db = rusqlite::Connection::open(h.home.path().join("data/brain.db")).unwrap();
    assert_eq!(db.execute("DELETE FROM room_shown", []).unwrap(), 2);
    assert_eq!(
        tick(&h, "2026-12-06T05:30:00Z").trim(),
        "0 unread asks posted"
    );
    delete_copies(&h);
    assert_eq!(
        tick(&h, "2026-12-06T07:24:36Z").trim(),
        "0 unread asks posted"
    );
}

fn delete_copies(h: &Home) {
    for entry in fs::read_dir(h.vault.path().join("rooms/lane-ana")).unwrap() {
        let path = entry.unwrap().path();
        if fs::read_to_string(&path).unwrap().contains("copy_of: ") {
            fs::remove_file(path).unwrap();
        }
    }
}

/// The read itself keeps what it showed, so no tick has to find the copy still there.
#[test]
fn a_copy_deleted_before_any_tick_saw_it_read_raises_no_slip() {
    let h = home();
    two_asks(&h);
    at(
        &h,
        "2026-12-06T05:22:36Z",
        &["room", "new", "--room", "lane-ana", "--as", "ana"],
    );
    delete_copies(&h);
    assert_eq!(
        tick(&h, "2026-12-06T07:24:36Z").trim(),
        "0 unread asks posted"
    );
}

/// How many shown asks are kept.
fn held(h: &Home) -> i64 {
    rusqlite::Connection::open(h.home.path().join("data/brain.db"))
        .unwrap()
        .query_row("SELECT count(*) FROM room_shown", [], |r| r.get(0))
        .unwrap()
}

/// What was shown is kept only while its ask can still be raised.
#[test]
fn what_was_shown_is_forgotten_with_its_ask() {
    let h = home();
    shown_both(&h);
    assert_eq!(held(&h), 2);
    tick(&h, "2026-12-14T07:24:36Z");
    assert_eq!(held(&h), 0);
}

/// What each way of reading the newest posts leaves for the tick, over the same two asks.
fn after_reading(read: impl FnOnce(&Home)) -> String {
    let h = home();
    two_asks(&h);
    read(&h);
    tick(&h, "2026-12-06T07:24:36Z").trim().to_string()
}

#[test]
fn an_ask_read_by_name_through_room_read_raises_no_slip() {
    let said = after_reading(|h| {
        h.run(&["room", "read", "--room", "lane-ana", "--as", "ana [c4e2a9]"]);
    });
    assert_eq!(said, "0 unread asks posted");
}

#[test]
fn an_ask_read_with_no_name_still_counts_as_unshown() {
    let said = after_reading(|h| {
        h.run(&["room", "read", "--room", "lane-ana"]);
    });
    assert_eq!(said, "2 unread asks posted");
}

#[test]
fn an_ask_read_through_the_room_read_tool_with_no_name_still_counts_as_unshown() {
    let said = after_reading(|h| {
        let mut m = Mcp::start(h);
        let (text, err) = m.text("room_read", json!({"room": "lane-ana"}));
        assert!(!err, "{text}");
    });
    assert_eq!(said, "2 unread asks posted");
}

/// The name this brain is set up under is not taken for the reader's. An ask for it is never a
/// slip, so only what was kept can tell.
#[test]
fn a_read_with_no_name_is_not_taken_for_the_persons_own() {
    let h = home();
    two_asks(&h);
    let path = h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    let me = config.lines().find(|l| l.starts_with("me = ")).unwrap();
    fs::write(&path, config.replacen(me, "me = \"ana\"", 1)).unwrap();
    h.run(&["room", "read", "--room", "lane-ana"]);
    assert_eq!(held(&h), 0);
    let mut m = Mcp::start(&h);
    let (text, err) = m.text("room_read", json!({"room": "lane-ana"}));
    assert!(!err, "{text}");
    assert_eq!(held(&h), 0);
}

#[test]
fn a_room_read_under_a_name_that_is_no_name_is_refused() {
    let h = home();
    two_asks(&h);
    let mut m = Mcp::start(&h);
    let (text, err) = m.text("room_read", json!({"room": "lane-ana", "as": "ana\nbo"}));
    assert!(err && text.contains("a name is 1 to 60"), "{text}");
    let out = h
        .brain()
        .args(["room", "read", "--room", "lane-ana", "--as", ""])
        .output()
        .unwrap();
    assert!(!out.status.success() && out.stdout.is_empty(), "{out:?}");
}

#[test]
fn an_ask_older_than_what_a_read_showed_still_counts_as_unshown() {
    let said = after_reading(|h| {
        h.run(&[
            "room", "read", "--room", "lane-ana", "--as", "ana", "--last", "1",
        ]);
    });
    assert_eq!(said, "1 unread ask posted");
}

#[test]
fn an_ask_read_through_the_room_read_tool_as_a_name_raises_no_slip() {
    let said = after_reading(|h| {
        let mut m = Mcp::start(h);
        let (text, err) = m.text("room_read", json!({"room": "lane-ana", "as": "ana"}));
        assert!(!err, "{text}");
    });
    assert_eq!(said, "0 unread asks posted");
}

#[test]
fn a_session_started_under_a_name_reads_as_it_through_room_read() {
    let said = after_reading(|h| {
        let mut m = Mcp::start_as(h, "ana");
        let (text, err) = m.text("room_read", json!({"room": "lane-ana"}));
        assert!(!err, "{text}");
    });
    assert_eq!(said, "0 unread asks posted");
}

#[test]
fn an_ask_cut_from_a_room_read_reply_still_counts_as_unshown() {
    let said = after_reading(|h| {
        // Newer posts that fill the reply, so both asks are left out of it.
        for n in 0..10 {
            h.put(
                &format!("rooms/lane-ana/20261206T0600{n:02}Z-long.md"),
                &format!("---\nauthor: bo\n---\n{}\n", "long ".repeat(8_000)),
            );
        }
        let mut m = Mcp::start(h);
        let (text, err) = m.text(
            "room_read",
            json!({"room": "lane-ana", "as": "ana", "last": 50}),
        );
        assert!(!err && text.contains("older not shown"));
    });
    assert_eq!(said, "2 unread asks posted");
}

/// An escape string a post leaves open must not eat the posts printed after it, which count as
/// shown.
#[test]
fn an_open_escape_in_one_post_hides_none_of_the_asks_after_it() {
    for command in ["read", "new"] {
        let h = home();
        two_asks(&h);
        h.put(
            "rooms/lane-ana/20261206T050000Z-log.md",
            "---\nauthor: bo\n---\nbuild log \u{1b}]8;;half a link\n",
        );
        let said = h.run(&["room", command, "--room", "lane-ana", "--as", "ana"]);
        assert!(
            said.contains("the export is in") && said.contains("spring catalogue"),
            "{command}: {said}"
        );
        assert!(!said.contains('\u{1b}'), "{command}: {said:?}");
    }
}

#[test]
fn the_name_a_room_read_call_gives_wins_over_the_servers() {
    let said = after_reading(|h| {
        let mut m = Mcp::start_as(h, "bo");
        let (text, err) = m.text("room_read", json!({"room": "lane-ana", "as": "ana"}));
        assert!(!err, "{text}");
    });
    assert_eq!(said, "0 unread asks posted");
}

#[test]
fn a_named_room_read_marks_nothing_seen() {
    let h = home();
    two_asks(&h);
    h.run(&["room", "read", "--room", "lane-ana", "--as", "ana"]);
    let mut m = Mcp::start(&h);
    let (text, err) = m.text("room_read", json!({"room": "lane-ana", "as": "ana"}));
    assert!(!err, "{text}");
    let new = h.run(&["room", "new", "--room", "lane-ana", "--as", "ana"]);
    assert!(
        new.contains("the export is in") && new.contains("spring catalogue"),
        "{new}"
    );
}

/// bo asks ana in lane-bo, ana reads only lane-ana, and `author` posts `text` in `room` after.
fn asked_and_answered(h: &Home, room: &str, author: &str, text: &str) -> String {
    tick(h, START);
    reads(h, "lane-ana", "ana", ANA_READ);
    ask(h, SECOND, "For ana, from bo: the export is in.");
    at(
        h,
        "2026-12-06T05:46:00Z",
        &["room", "post", "--room", room, "--as", author, text],
    )
}

const ANSWER: &str = "For bo, from ana: done, it is out.";

#[test]
fn an_ask_answered_to_the_asker_is_shown() {
    let h = home();
    slips_room(&h, "slips-inbox");
    asked_and_answered(&h, "lane-bo", "ana", ANSWER);
    assert_eq!(
        tick(&h, "2026-12-06T07:24:36Z").trim(),
        "0 unread asks posted"
    );
    assert!(slips_in(&h, "slips-inbox").is_empty());
}

/// Where the answer is posted says nothing: it is the address that says who it answers.
#[test]
fn an_answer_to_the_asker_in_any_room_shows_the_ask() {
    let h = home();
    slips_room(&h, "slips-inbox");
    asked_and_answered(&h, "zed-room", "ana", ANSWER);
    assert_eq!(
        tick(&h, "2026-12-06T07:24:36Z").trim(),
        "0 unread asks posted"
    );
}

#[test]
fn an_ask_answered_by_a_session_of_the_addressee_to_a_session_of_the_asker_is_shown() {
    let h = home();
    slips_room(&h, "slips-inbox");
    asked_and_answered(
        &h,
        "lane-bo",
        "ana [c4e2a9]",
        "For the Bo (lane) c4e2a9, from ana: done.",
    );
    assert_eq!(
        tick(&h, "2026-12-06T07:24:36Z").trim(),
        "0 unread asks posted"
    );
}

/// A post in the asker's room that names nobody is no answer: a room alone is never evidence.
#[test]
fn an_unaddressed_post_in_the_askers_room_shows_nothing() {
    let h = home();
    slips_room(&h, "slips-inbox");
    asked_and_answered(&h, "lane-bo", "ana", "done, it is out");
    assert_eq!(
        tick(&h, "2026-12-06T07:24:36Z").trim(),
        "1 unread ask posted"
    );
}

#[test]
fn a_post_by_the_addressee_to_someone_else_shows_nothing() {
    let h = home();
    slips_room(&h, "slips-inbox");
    asked_and_answered(&h, "lane-bo", "ana", "For cy, from ana: done.");
    assert_eq!(
        tick(&h, "2026-12-06T07:24:36Z").trim(),
        "1 unread ask posted"
    );
}

#[test]
fn an_answer_to_the_asker_by_someone_else_shows_nothing() {
    let h = home();
    slips_room(&h, "slips-inbox");
    asked_and_answered(&h, "lane-bo", "cy", "For bo, from cy: done.");
    assert_eq!(
        tick(&h, "2026-12-06T07:24:36Z").trim(),
        "1 unread ask posted"
    );
}

#[test]
fn an_answer_to_the_asker_before_the_ask_shows_nothing() {
    let h = home();
    slips_room(&h, "slips-inbox");
    tick(&h, START);
    reads(&h, "lane-ana", "ana", ANA_READ);
    at(
        &h,
        FIRST,
        &["room", "post", "--room", "lane-bo", "--as", "ana", ANSWER],
    );
    ask(&h, SECOND, "For ana, from bo: the export is in.");
    assert_eq!(
        tick(&h, "2026-12-06T07:24:36Z").trim(),
        "1 unread ask posted"
    );
}

#[test]
fn an_answer_for_one_of_two_addressees_shows_nothing_to_the_other() {
    let h = home();
    slips_room(&h, "slips-inbox");
    tick(&h, START);
    reads(&h, "lane-ana", "ana", ANA_READ);
    reads(&h, "lane-cy", "cy", ANA_READ);
    ask(&h, SECOND, "For ana and cy, from bo: the export is in.");
    at(
        &h,
        "2026-12-06T05:46:00Z",
        &["room", "post", "--room", "lane-bo", "--as", "ana", ANSWER],
    );
    assert_eq!(
        tick(&h, "2026-12-06T07:24:36Z").trim(),
        "1 unread ask posted"
    );
    let slips = slips_in(&h, "slips-inbox");
    assert!(slips[0].contains("owes: cy"), "{slips:?}");
}

/// A copied name was sent the ask and owes nothing, wherever it stands in the copy list.
#[test]
fn a_copied_name_owes_no_answer() {
    let h = home();
    slips_room(&h, "slips-inbox");
    tick(&h, START);
    reads(&h, "lane-ana", "ana", ANA_READ);
    reads(&h, "lane-cy", "cy", ANA_READ);
    reads(&h, "lane-dee", "dee", ANA_READ);
    ask(
        &h,
        SECOND,
        "For ana, cc cy, dee, from bo: the export is in.",
    );
    assert_eq!(
        tick(&h, "2026-12-06T07:24:36Z").trim(),
        "1 unread ask posted"
    );
    let slips = slips_in(&h, "slips-inbox");
    assert!(slips[0].contains("owes: ana"), "{slips:?}");
}

/// A copy can be about something else, so copying the asker answers nothing.
#[test]
fn a_reply_that_only_copies_the_asker_is_no_answer() {
    let h = home();
    slips_room(&h, "slips-inbox");
    tick(&h, START);
    reads(&h, "lane-ana", "ana", ANA_READ);
    reads(&h, "lane-cy", "cy", ANA_READ);
    ask(&h, SECOND, "For ana, from bo: the export is in.");
    at(
        &h,
        "2026-12-06T05:46:00Z",
        &[
            "room",
            "post",
            "--room",
            "lane-ana",
            "--as",
            "ana",
            "For cy, cc bo: the paper is here.",
        ],
    );
    assert_eq!(
        tick(&h, "2026-12-06T07:24:36Z").trim(),
        "1 unread ask posted"
    );
}

/// The person is never an addressee who owes, but an answer to them is still an answer.
#[test]
fn an_answer_to_the_person_shows_their_ask() {
    let h = home();
    slips_room(&h, "slips-inbox");
    let path = h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    let me = config.lines().find(|l| l.starts_with("me = ")).unwrap();
    fs::write(&path, config.replacen(me, "me = \"bo\"", 1)).unwrap();
    asked_and_answered(&h, "zed-room", "ana", ANSWER);
    assert_eq!(
        tick(&h, "2026-12-06T07:24:36Z").trim(),
        "0 unread asks posted"
    );
}

#[test]
fn a_copy_of_the_addressees_own_ask_is_no_answer() {
    let h = home();
    slips_room(&h, "slips-inbox");
    tick(&h, START);
    reads(&h, "lane-ana", "ana", ANA_READ);
    reads(&h, "lane-bo", "bo", ANA_READ);
    ask(&h, SECOND, "For ana, from bo: the export is in.");
    // Ana asks bo from a room bo does not read: brain copies it into lane-bo under ana's name.
    let said = at(
        &h,
        "2026-12-06T05:46:00Z",
        &[
            "room",
            "post",
            "--room",
            "inbox",
            "--as",
            "ana",
            "For bo, from ana: which export?",
        ],
    );
    assert!(said.contains("copied to lane-bo"), "{said}");
    // With the original gone, only the copy speaks to bo.
    let original = h.post_path(&said);
    fs::remove_file(h.vault.path().join(original)).unwrap();
    tick(&h, "2026-12-06T07:24:36Z");
    let slips = slips_in(&h, "slips-inbox");
    assert!(slips.iter().any(|s| s.contains("owes: ana")), "{slips:?}");
}

/// Twelve hours on, a copy is no post of the addressee's either: only the words it repeats were,
/// and they are gone.
#[test]
fn a_copy_is_no_post_against_unanswered() {
    let h = home();
    slips_room(&h, "slips-inbox");
    tick(&h, START);
    reads(&h, "lane-ana", "ana", ANA_READ);
    reads(&h, "lane-bo", "bo", ANA_READ);
    ask(&h, SECOND, "For ana, from bo: the export is in.");
    at(
        &h,
        "2026-12-06T05:40:00Z",
        &["room", "new", "--room", "lane-ana", "--as", "ana"],
    );
    let said = at(
        &h,
        "2026-12-06T05:46:00Z",
        &[
            "room",
            "post",
            "--room",
            "inbox",
            "--as",
            "ana",
            "For bo, from ana: which export?",
        ],
    );
    assert!(said.contains("copied to lane-bo"), "{said}");
    let original = h.post_path(&said);
    fs::remove_file(h.vault.path().join(original)).unwrap();
    assert_eq!(
        tick(&h, "2026-12-06T07:24:36Z").trim(),
        "0 unread asks posted"
    );
    tick(&h, "2026-12-06T17:52:36Z");
    let listed = h.run(&["unread-asks"]);
    assert_eq!(
        listed.matches("unanswered (shadow, not posted)").count(),
        1,
        "{listed}"
    );
}

/// Once an answer shows the ask was read, it stays read: the answer gone later leaves an ask
/// read and not answered, never one not shown.
#[test]
fn an_answered_ask_stays_shown_after_the_answer_goes() {
    let h = home();
    slips_room(&h, "slips-inbox");
    let answer = h.post_path(&asked_and_answered(&h, "lane-bo", "ana", ANSWER));
    assert_eq!(
        tick(&h, "2026-12-06T07:24:36Z").trim(),
        "0 unread asks posted"
    );
    fs::remove_file(h.vault.path().join(answer)).unwrap();
    assert_eq!(
        tick(&h, "2026-12-06T17:52:36Z").trim(),
        "0 unread asks posted"
    );
    let listed = h.run(&["unread-asks"]);
    assert_eq!(
        listed.matches("unanswered (shadow, not posted)").count(),
        1,
        "{listed}"
    );
}

/// The old spellings: the command `brain slips` and the config key `[rooms] slips`.
#[test]
fn the_old_command_and_config_key_still_work() {
    let h = home();
    let path = h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    fs::write(
        &path,
        format!("{config}\n[rooms]\nslips = \"slips-inbox\"\n"),
    )
    .unwrap();
    two_asks(&h);
    assert_eq!(
        at(&h, "2026-12-06T07:24:36Z", &["slips", "tick"]).trim(),
        "2 unread asks posted"
    );
    assert_eq!(slips_in(&h, "slips-inbox").len(), 2);
    let new = h.run(&["unread-asks", "--json"]);
    assert_eq!(h.run(&["slips", "--json"]), new);
    assert_eq!(h.run(&["slips"]), h.run(&["unread-asks"]));
}

#[test]
fn the_old_config_key_is_checked_like_the_new_one() {
    let h = home();
    let path = h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    fs::write(&path, format!("{config}\n[rooms]\nslips = \"Bad Room\"\n")).unwrap();
    let status = h.run(&["status"]);
    assert!(
        status.contains("[rooms] unread_asks = \"Bad Room\" is no room name"),
        "{status}"
    );
}

#[test]
fn a_config_with_both_room_keys_still_loads_and_the_new_one_wins() {
    let h = home();
    let path = h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    fs::write(
        &path,
        format!("{config}\n[rooms]\nslips = \"old-inbox\"\nunread_asks = \"new-inbox\"\n"),
    )
    .unwrap();
    two_asks(&h);
    assert_eq!(
        at(&h, "2026-12-06T07:24:36Z", &["unread-asks", "tick"]).trim(),
        "2 unread asks posted"
    );
    assert_eq!(slips_in(&h, "new-inbox").len(), 2);
    assert_eq!(slips_in(&h, "old-inbox").len(), 0);
}
