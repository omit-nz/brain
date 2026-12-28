//! `brain listen`: what brain's plugin starts in each Claude Code session. It hears the rooms its
//! session follows, one fenced line a post, and nothing while they are quiet.

use std::fs;
use std::io::{BufRead, BufReader};
use std::process::{Child, Stdio};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use serde_json::json;
use sha2::{Digest, Sha256};

use super::{Home, woken};

const T: &str = "2026-11-26T08:00:00Z";
/// What a loaded CI runner may take to wake a listener.
const BOUND: Duration = Duration::from_secs(20);
/// How long a test waits to be sure a line is not coming.
const QUIET: Duration = Duration::from_secs(2);

fn home() -> Home {
    let h = Home::new();
    h.init();
    h
}

fn post_in(h: &Home, room: &str, author: &str, text: &str) {
    h.run(&[
        "--now", T, "room", "post", text, "--room", room, "--as", author,
    ]);
}

fn data(h: &Home) -> std::path::PathBuf {
    h.home.path().join("data")
}

/// Writes what `session` follows, as its MCP server writes it.
fn follows(h: &Home, session: &str, all: serde_json::Value) {
    let dir = data(h).join("push");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(format!("{session}.json")), all.to_string()).unwrap();
}

fn follow(h: &Home, session: &str, room: &str, reader: &str) {
    follows(
        h,
        session,
        json!([{"kind": "room", "room": room, "as": reader, "named": false}]),
    );
}

fn watch_mark(h: &Home, room: &str, reader: &str) -> std::path::PathBuf {
    let hash = Sha256::digest(format!("{room}\0{reader}").as_bytes());
    let key: String = hash.iter().map(|b| format!("{b:02x}")).collect();
    data(h).join("room-readers").join(format!("{key}.watch"))
}

/// Makes `holder` the reader of `room` under `reader`, as a join does.
fn hold(h: &Home, room: &str, reader: &str, holder: &str) {
    let at = watch_mark(h, room, reader);
    fs::create_dir_all(at.parent().unwrap()).unwrap();
    fs::write(at, format!("session:{holder}")).unwrap();
}

pub(crate) struct Listener {
    pub(crate) child: Child,
    lines: Receiver<String>,
    /// What it said on stderr up to its ready line.
    said: String,
}

impl Listener {
    /// `brain listen` for `session`, once it says on stderr what it is doing.
    pub(crate) fn start(h: &Home, session: Option<&str>, env: &[(&str, &str)]) -> Listener {
        let mut cmd = h.command();
        cmd.arg("listen")
            .env_remove("CLAUDE_CODE_SESSION_ID")
            .envs(env.iter().copied())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(s) = session {
            cmd.env("CLAUDE_CODE_SESSION_ID", s);
        }
        let mut child = cmd.spawn().unwrap();
        let mut err = BufReader::new(child.stderr.take().unwrap());
        // A follow that does not read or has given way is said before the ready line.
        let mut said = String::new();
        if let Some(s) = session {
            while !said.lines().any(|l| {
                l.starts_with(&format!("listening for {s}")) || l.starts_with("another listener")
            }) {
                assert!(err.read_line(&mut said).unwrap() > 0, "{said:?}");
            }
        } else {
            err.read_line(&mut said).unwrap();
        }
        std::thread::spawn(move || for _ in err.lines() {});
        let out = BufReader::new(child.stdout.take().unwrap());
        let (tx, lines) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for l in out.lines() {
                if tx.send(l.unwrap()).is_err() {
                    break;
                }
            }
        });
        Listener { child, lines, said }
    }

    pub(crate) fn next(&self, within: Duration) -> Option<String> {
        self.lines.recv_timeout(within).ok()
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A timed re-read would hear the post too, so a test of the event's wake names one past `BOUND`.
const NO_REREAD: &[(&str, &str)] = &[("BRAIN_TEST_REREAD_MS", "60000")];

#[test]
fn a_post_in_a_followed_room_reaches_the_listener() {
    let h = home();
    follow(&h, "s1", "squads", "lane");
    hold(&h, "squads", "lane", "s1");
    // The room is there before the watch: a folder made while it is armed goes unheard.
    post_in(&h, "squads", "chief", "makes the room");
    let l = Listener::start(&h, Some("s1"), NO_REREAD);
    assert!(l.next(BOUND).unwrap().contains("makes the room"));
    let line = woken(
        &|d| l.next(d),
        &|t| {
            post_in(&h, "squads", "chief", t);
        },
        "first line\nsecond line",
        "first line",
    );
    assert!(line.starts_with("<post "), "{line}");
    assert!(line.contains("first line&#10;second line"), "{line}");
    post_in(&h, "board", "chief", "not followed");
    assert_eq!(l.next(QUIET), None);
}

#[test]
fn a_follow_written_before_the_listener_starts_is_heard() {
    let h = home();
    follow(&h, "s1", "squads", "lane");
    hold(&h, "squads", "lane", "s1");
    post_in(&h, "squads", "chief", "waiting already");
    let l = Listener::start(&h, Some("s1"), &[]);
    assert!(l.next(BOUND).unwrap().contains("waiting already"));
}

#[test]
fn a_follow_added_while_listening_is_heard() {
    let h = home();
    post_in(&h, "squads", "chief", "makes the room");
    let l = Listener::start(&h, Some("s1"), NO_REREAD);
    hold(&h, "squads", "lane", "s1");
    follow(&h, "s1", "squads", "lane");
    // The follow is read on its file's event; a post made once it has had time to land is heard.
    std::thread::sleep(Duration::from_millis(500));
    woken(
        &|d| l.next(d),
        &|t| {
            // The follows file's own event is lost too if it lands while the watch is armed.
            follow(&h, "s1", "squads", "lane");
            post_in(&h, "squads", "chief", t);
        },
        "after the join",
        "after the join",
    );
}

#[test]
fn a_room_held_by_another_session_is_skipped() {
    let h = home();
    follow(&h, "s1", "squads", "lane");
    hold(&h, "squads", "lane", "other");
    let l = Listener::start(&h, Some("s1"), &[]);
    post_in(&h, "squads", "chief", "for the other");
    assert_eq!(l.next(QUIET), None);
    hold(&h, "squads", "lane", "s1");
    post_in(&h, "squads", "chief", "for me again");
    let line = l.next(BOUND).expect("a join of its own took the room back");
    assert!(
        line.contains("for the other") || line.contains("for me again"),
        "{line}"
    );
}

#[test]
fn a_room_watch_started_later_takes_the_room() {
    let h = home();
    follow(&h, "s1", "squads", "lane");
    hold(&h, "squads", "lane", "s1");
    let l = Listener::start(&h, Some("s1"), &[]);
    let mut watch = h
        .command()
        .args(["room", "watch", "--room", "squads", "--as", "lane"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut err = BufReader::new(watch.stderr.take().unwrap());
    let mut first = String::new();
    err.read_line(&mut first).unwrap();
    assert!(first.starts_with("watching "), "{first:?}");
    post_in(&h, "squads", "chief", "to the newest");
    let mut out = BufReader::new(watch.stdout.take().unwrap());
    let mut got = String::new();
    out.read_line(&mut got).unwrap();
    assert!(got.contains("to the newest"), "{got}");
    assert_eq!(l.next(QUIET), None);
    let _ = watch.kill();
    let _ = watch.wait();
}

#[test]
fn own_posts_are_not_pushed() {
    let h = home();
    follow(&h, "s1", "squads", "lane");
    hold(&h, "squads", "lane", "s1");
    let l = Listener::start(&h, Some("s1"), &[]);
    post_in(&h, "squads", "lane", "my own");
    post_in(&h, "squads", "chief", "theirs");
    // The first line is the chief's, so its own was passed over.
    let line = l.next(BOUND).expect("the chief's post");
    assert!(line.contains("theirs"), "{line}");
    // What it has seen is saved before the room is read again, so once a post made after that line is
    // heard, its own is saved.
    post_in(&h, "squads", "chief", "later");
    let line = l.next(BOUND).expect("the later post");
    assert!(line.contains("later"), "{line}");
    let new = h.run(&["room", "new", "--as", "lane"]);
    assert!(!new.contains("my own"), "{new}");
}

#[test]
fn an_unknown_follow_kind_is_skipped() {
    let h = home();
    follows(
        &h,
        "s1",
        json!([{"kind": "due"}, {"kind": "room", "room": "squads", "as": "lane", "named": false}]),
    );
    hold(&h, "squads", "lane", "s1");
    let l = Listener::start(&h, Some("s1"), &[]);
    post_in(&h, "squads", "chief", "still heard");
    assert!(l.next(BOUND).unwrap().contains("still heard"));
}

#[test]
fn a_follows_file_that_does_not_parse_is_heard_once_fixed() {
    let h = home();
    let dir = data(&h).join("push");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("s1.json"), r#"[{"kind":"room""#).unwrap();
    hold(&h, "squads", "lane", "s1");
    let l = Listener::start(&h, Some("s1"), &[]);
    post_in(&h, "squads", "chief", "too early");
    assert_eq!(l.next(QUIET), None);
    follow(&h, "s1", "squads", "lane");
    let line = l.next(BOUND).expect("the fixed file was read");
    assert!(line.contains("too early"), "{line}");
}

#[test]
fn two_follows_under_two_names_each_keep_their_own_rules() {
    let h = home();
    follows(
        &h,
        "s1",
        json!([
            {"kind": "room", "room": "chief-inbox", "as": "chief of staff", "named": false},
            {"kind": "room", "room": "squads", "as": "cos", "named": false},
        ]),
    );
    hold(&h, "chief-inbox", "chief of staff", "s1");
    hold(&h, "squads", "cos", "s1");
    let l = Listener::start(&h, Some("s1"), &[]);
    post_in(&h, "squads", "cos", "own in squads");
    post_in(&h, "chief-inbox", "cos", "to the chief");
    let line = l.next(BOUND).expect("the chief-inbox post");
    assert!(line.contains("to the chief"), "{line}");
    assert_eq!(l.next(QUIET), None);
}

#[test]
fn a_followed_room_made_after_the_listener_starts_is_heard() {
    let h = home();
    follow(&h, "s1", "fresh", "lane");
    hold(&h, "fresh", "lane", "s1");
    let l = Listener::start(&h, Some("s1"), &[]);
    post_in(&h, "fresh", "chief", "first ever");
    assert!(l.next(BOUND).unwrap().contains("first ever"));
}

#[test]
fn a_quiet_followed_room_still_counts_as_read() {
    let h = home();
    post_in(&h, "squads", "chief", "make the room");
    follow(&h, "s1", "squads", "lane");
    hold(&h, "squads", "lane", "s1");
    let l = Listener::start(&h, Some("s1"), &[("BRAIN_TEST_REREAD_MS", "1500")]);
    assert!(l.next(BOUND).is_some());
    let read = watch_mark(&h, "squads", "lane").with_extension("read");
    // None while the file cannot be read, which sorts below every time and so is waited out.
    let stamp = || fs::metadata(&read).and_then(|m| m.modified()).ok();
    let heard = stamp();
    assert!(heard.is_some(), "no read stamp");
    // Read again on the re-read, with nothing new to show: waited for, since a loaded runner takes
    // longer than the interval.
    let until = Instant::now() + BOUND;
    while stamp() <= heard {
        assert!(Instant::now() < until, "the quiet room was not read again");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// `brain listen` whose stdout nobody reads, once it has said what it is doing.
#[cfg(unix)]
fn unread(h: &Home, session: Option<&str>) -> (Child, std::process::ChildStdout) {
    let mut cmd = h.command();
    cmd.arg("listen")
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env("BRAIN_TEST_REREAD_MS", "300")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(s) = session {
        cmd.env("CLAUDE_CODE_SESSION_ID", s);
    }
    let mut child = cmd.spawn().unwrap();
    let mut err = BufReader::new(child.stderr.take().unwrap());
    let mut first = String::new();
    err.read_line(&mut first).unwrap();
    std::thread::spawn(move || for _ in err.lines() {});
    let out = child.stdout.take().unwrap();
    (child, out)
}

#[cfg(unix)]
#[test]
fn no_session_id_prints_nothing() {
    let h = home();
    follow(&h, "s1", "squads", "lane");
    hold(&h, "squads", "lane", "s1");
    let l = Listener::start(&h, None, &[]);
    post_in(&h, "squads", "chief", "nobody listens");
    assert_eq!(l.next(QUIET), None);
    let (mut child, out) = unread(&h, None);
    drop(out);
    let ended = ends_within(&mut child, BOUND);
    assert!(ended.expect("it kept running").success());
}

#[cfg(unix)]
#[test]
fn a_second_listener_for_one_session_prints_nothing() {
    let h = home();
    follow(&h, "s1", "squads", "lane");
    hold(&h, "squads", "lane", "s1");
    let first = Listener::start(&h, Some("s1"), &[]);
    let second = Listener::start(&h, Some("s1"), &[]);
    post_in(&h, "squads", "chief", "once only");
    assert!(first.next(BOUND).unwrap().contains("once only"));
    assert_eq!(second.next(QUIET), None);
}

#[cfg(unix)]
#[test]
fn a_closed_reader_ends_the_listener_and_keeps_its_follows() {
    let h = home();
    follow(&h, "s1", "squads", "lane");
    let (mut child, out) = unread(&h, Some("s1"));
    drop(out);
    let ended = ends_within(&mut child, BOUND);
    assert!(ended.expect("it kept listening").success());
    assert!(data(&h).join("push/s1.json").exists());
}

#[cfg(unix)]
fn ends_within(child: &mut Child, within: Duration) -> Option<std::process::ExitStatus> {
    let end = Instant::now() + within;
    while Instant::now() < end {
        if let Some(s) = child.try_wait().unwrap() {
            return Some(s);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    None
}

/// `brain mcp --as lane` in session `id`, as Claude Code starts it.
fn server(h: &Home, id: &str) -> super::mcp::Mcp {
    super::mcp::Mcp::spawn(h, &[("CLAUDE_CODE_SESSION_ID", id)], &["--as", "lane"])
}

const JOINED: &str =
    "Joined squads as lane. Each new post now wakes this session on its own; run no watcher.";
const TOOK: &str = "Another session following squads as lane no longer hears it.";

#[test]
fn room_join_with_a_live_listener_pushes() {
    let h = home();
    let l = Listener::start(&h, Some("s1"), &[]);
    let (text, err) = server(&h, "s1").text("room_join", json!({"room": "squads"}));
    assert!(!err, "{text}");
    assert!(text.ends_with(JOINED), "{text}");
    assert!(!text.contains("room watch"), "{text}");
    post_in(&h, "squads", "chief", "pushed");
    assert!(l.next(BOUND).unwrap().contains("pushed"));
}

#[test]
fn room_join_with_no_listener_gives_the_command() {
    let h = home();
    let (text, _) = server(&h, "s1").text("room_join", json!({"room": "squads"}));
    assert!(text.contains("room watch --room="), "{text}");
    assert!(!text.contains("Joined squads"), "{text}");
}

#[test]
fn a_second_session_joining_takes_the_room() {
    let h = home();
    let first = Listener::start(&h, Some("s1"), &[]);
    let second = Listener::start(&h, Some("s2"), &[]);
    let (one, _) = server(&h, "s1").text("room_join", json!({"room": "squads"}));
    assert!(!one.contains(TOOK), "{one}");
    let (two, _) = server(&h, "s2").text("room_join", json!({"room": "squads"}));
    assert!(two.ends_with(&format!("{JOINED}\n{TOOK}")), "{two}");
    post_in(&h, "squads", "chief", "to the successor");
    assert!(second.next(BOUND).unwrap().contains("to the successor"));
    assert_eq!(first.next(QUIET), None);
}

#[test]
fn no_takeover_line_for_a_dead_holder() {
    let h = home();
    let _l = Listener::start(&h, Some("s1"), &[]);
    hold(&h, "squads", "lane", "gone");
    let (text, _) = server(&h, "s1").text("room_join", json!({"room": "squads"}));
    assert!(text.ends_with(JOINED), "{text}");
    // A mark left by `brain room watch` names no session.
    fs::write(
        watch_mark(&h, "squads", "lane"),
        uuid::Uuid::now_v7().to_string(),
    )
    .unwrap();
    let (text, _) = server(&h, "s1").text("room_join", json!({"room": "squads"}));
    assert!(text.ends_with(JOINED), "{text}");
}

#[test]
fn two_joins_sent_together_both_land() {
    let h = home();
    let _l = Listener::start(&h, Some("s1"), &[]);
    server(&h, "s1").call_together(
        "room_join",
        [json!({"room": "alpha"}), json!({"room": "beta"})],
        Duration::ZERO,
    );
    let all: serde_json::Value =
        serde_json::from_slice(&fs::read(data(&h).join("push/s1.json")).unwrap()).unwrap();
    let mut rooms: Vec<&str> = all
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["room"].as_str().unwrap())
        .collect();
    rooms.sort();
    assert_eq!(rooms, ["alpha", "beta"]);
}

#[test]
fn room_leave_stops_the_push() {
    let h = home();
    let l = Listener::start(&h, Some("s1"), &[]);
    let mut m = server(&h, "s1");
    m.text("room_join", json!({"room": "squads"}));
    let (left, _) = m.text("room_leave", json!({"room": "squads"}));
    assert_eq!(left, "Left squads.");
    std::thread::sleep(Duration::from_millis(500));
    post_in(&h, "squads", "chief", "after leaving");
    assert_eq!(l.next(QUIET), None);
    let (again, _) = m.text("room_leave", json!({"room": "squads"}));
    assert_eq!(again, "This session was not following squads.");
}

#[test]
fn a_leave_while_the_watch_is_set_again_is_heard() {
    let h = home();
    // No re-read, which would put a missed change right before long.
    let env = [NO_REREAD[0], ("BRAIN_TEST_REARM_MS", "1500")];
    let l = Listener::start(&h, Some("s1"), &env);
    std::thread::sleep(Duration::from_millis(2500));
    let mut m = server(&h, "s1");
    m.text("room_join", json!({"room": "squads"}));
    // The listener has read the join and is between its two watches.
    std::thread::sleep(Duration::from_millis(500));
    m.text("room_leave", json!({"room": "squads"}));
    std::thread::sleep(Duration::from_millis(4000));
    post_in(&h, "squads", "chief", "after leaving");
    assert_eq!(l.next(QUIET), None);
}

#[test]
fn a_leave_as_the_room_is_first_made_is_heard() {
    let h = home();
    let env = [NO_REREAD[0], ("BRAIN_TEST_REARM_MS", "1500")];
    let l = Listener::start(&h, Some("s1"), &env);
    std::thread::sleep(Duration::from_millis(2500));
    let mut m = server(&h, "s1");
    m.text("room_join", json!({"room": "squads"}));
    std::thread::sleep(Duration::from_millis(4000));
    // The first post makes the room, so the watch is set again.
    post_in(&h, "squads", "chief", "first");
    std::thread::sleep(Duration::from_millis(500));
    m.text("room_leave", json!({"room": "squads"}));
    std::thread::sleep(Duration::from_millis(4000));
    post_in(&h, "squads", "chief", "after leaving");
    while let Some(line) = l.next(QUIET) {
        assert!(!line.contains("after leaving"), "{line}");
    }
}

#[test]
fn a_post_during_the_join_is_never_lost() {
    let h = home();
    let l = Listener::start(&h, Some("s1"), &[]);
    post_in(&h, "squads", "chief", "just before");
    let (text, _) = server(&h, "s1").text("room_join", json!({"room": "squads"}));
    let pushed = l.next(QUIET).unwrap_or_default();
    assert!(
        text.contains("just before") || pushed.contains("just before"),
        "{text}"
    );
}

#[test]
fn leftover_follows_are_swept() {
    let h = home();
    let _l = Listener::start(&h, Some("s1"), &[]);
    follows(&h, "old", json!([]));
    let old = data(&h).join("push/old.json");
    let week_ago = fs::metadata(&old).and_then(|m| m.modified()).unwrap()
        - Duration::from_secs(8 * 24 * 60 * 60);
    fs::File::options()
        .write(true)
        .open(&old)
        .unwrap()
        .set_modified(week_ago)
        .unwrap();
    follows(&h, "recent", json!([]));
    server(&h, "s1").text("room_join", json!({"room": "squads"}));
    assert!(!old.exists());
    assert!(data(&h).join("push/recent.json").exists());
    assert!(data(&h).join("push/s1.json").exists());
}

fn vault_rooms(h: &Home) -> std::path::PathBuf {
    h.vault.path().join("rooms")
}

#[test]
fn a_room_gone_bad_leaves_the_others_heard() {
    let h = home();
    follows(
        &h,
        "s1",
        json!([
            {"kind": "room", "room": "alpha", "as": "lane", "named": false},
            {"kind": "room", "room": "beta", "as": "lane", "named": false},
        ]),
    );
    hold(&h, "alpha", "lane", "s1");
    hold(&h, "beta", "lane", "s1");
    post_in(&h, "alpha", "chief", "a");
    post_in(&h, "beta", "chief", "b");
    let l = Listener::start(&h, Some("s1"), &[]);
    assert!(l.next(BOUND).is_some());
    assert!(l.next(BOUND).is_some());
    // A file where the room's folder was cannot be read as a room.
    let beta = vault_rooms(&h).join("beta");
    fs::remove_dir_all(&beta).unwrap();
    fs::write(&beta, "not a room").unwrap();
    std::thread::sleep(Duration::from_millis(500));
    post_in(&h, "alpha", "chief", "still heard");
    let line = l.next(BOUND).expect("the good room was still heard");
    assert!(line.contains("still heard"), "{line}");
}

/// Ages a file in brain's data folder by eight days.
fn age(h: &Home, rel: &str) {
    let at = data(h).join(rel);
    let old = fs::metadata(&at).and_then(|m| m.modified()).unwrap()
        - Duration::from_secs(8 * 24 * 60 * 60);
    fs::File::options()
        .write(true)
        .open(&at)
        .unwrap()
        .set_modified(old)
        .unwrap();
}

#[test]
fn a_session_that_never_joined_is_swept_and_a_live_one_kept() {
    let h = home();
    let _l = Listener::start(&h, Some("s1"), &[]);
    let _live = Listener::start(&h, Some("live"), &[]);
    fs::write(data(&h).join("push/never.lock"), "").unwrap();
    age(&h, "push/never.lock");
    age(&h, "push/live.lock");
    server(&h, "s1").text("room_join", json!({"room": "squads"}));
    assert!(!data(&h).join("push/never.lock").exists());
    assert!(data(&h).join("push/live.lock").exists());
}

#[cfg(unix)]
#[test]
fn a_refused_watch_leaves_the_room_to_its_holder() {
    let h = home();
    post_in(&h, "other", "chief", "makes the rooms folder");
    let away = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(away.path(), vault_rooms(&h).join("squads")).unwrap();
    hold(&h, "squads", "lane", "s1");
    let out = h
        .command()
        .args(["room", "watch", "--room", "squads", "--as", "lane"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let mark = fs::read_to_string(watch_mark(&h, "squads", "lane")).unwrap();
    assert_eq!(mark, "session:s1");
}

#[cfg(unix)]
#[test]
fn a_refused_join_follows_nothing() {
    let h = home();
    let _l = Listener::start(&h, Some("s1"), &[]);
    post_in(&h, "other", "chief", "makes the rooms folder");
    let away = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(away.path(), vault_rooms(&h).join("squads")).unwrap();
    let (text, err) = server(&h, "s1").text("room_join", json!({"room": "squads"}));
    assert!(err, "{text}");
    assert!(!data(&h).join("push/s1.json").exists());
    assert!(!watch_mark(&h, "squads", "lane").exists());
}

#[test]
fn no_takeover_line_once_the_other_left() {
    let h = home();
    let _first = Listener::start(&h, Some("s1"), &[]);
    let _second = Listener::start(&h, Some("s2"), &[]);
    let mut one = server(&h, "s1");
    one.text("room_join", json!({"room": "squads"}));
    one.text("room_leave", json!({"room": "squads"}));
    let (two, _) = server(&h, "s2").text("room_join", json!({"room": "squads"}));
    assert!(two.ends_with(JOINED), "{two}");
}

#[test]
fn a_join_keeps_a_follow_of_a_later_kind() {
    let h = home();
    let _l = Listener::start(&h, Some("s1"), &[]);
    follows(&h, "s1", json!([{"kind": "due", "within": 3}]));
    server(&h, "s1").text("room_join", json!({"room": "squads"}));
    let all: serde_json::Value =
        serde_json::from_slice(&fs::read(data(&h).join("push/s1.json")).unwrap()).unwrap();
    let kinds: Vec<&str> = all
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["due", "room"]);
}

#[test]
fn another_sessions_follows_wake_nothing() {
    let h = home();
    follow(&h, "s1", "squads", "lane");
    hold(&h, "squads", "lane", "s1");
    post_in(&h, "squads", "chief", "first");
    // The timed re-reads stamp the mark too, and the first comes a second in.
    let l = Listener::start(&h, Some("s1"), &[("BRAIN_TEST_REREAD_MS", "60000")]);
    assert!(l.next(BOUND).is_some());
    let read = watch_mark(&h, "squads", "lane").with_extension("read");
    let stamp = || fs::metadata(&read).and_then(|m| m.modified()).unwrap();
    // macOS can tell of a folder made before the watch seconds late, and that event reads again.
    // It does not come back, where a listener that reads for another session's file does each time.
    let quiet = (0..5).any(|_| {
        std::thread::sleep(Duration::from_secs(1));
        let before = stamp();
        follows(&h, "s2", json!([]));
        std::thread::sleep(Duration::from_secs(1));
        stamp() == before
    });
    assert!(quiet, "another session's file made it read again");
}

#[test]
fn a_room_given_way_is_said_before_the_ready_line() {
    let h = home();
    follows(
        &h,
        "s1",
        json!([
            {"kind": "room", "room": "alpha", "as": "lane", "named": false},
            {"kind": "room", "room": "beta", "as": "lane", "named": false},
        ]),
    );
    hold(&h, "alpha", "lane", "s1");
    hold(&h, "beta", "lane", "other");
    let l = Listener::start(&h, Some("s1"), &[]);
    assert!(l.said.contains("in beta took over"), "{:?}", l.said);
}

#[cfg(unix)]
#[test]
fn a_second_listener_ends_when_its_reader_goes() {
    let h = home();
    let _first = Listener::start(&h, Some("s1"), &[]);
    let (mut child, out) = unread(&h, Some("s1"));
    drop(out);
    let ended = ends_within(&mut child, BOUND);
    assert!(ended.expect("it kept running").success());
}

#[cfg(unix)]
#[test]
fn a_closed_reader_after_a_post_ends_the_listener() {
    let h = home();
    follow(&h, "s1", "squads", "lane");
    hold(&h, "squads", "lane", "s1");
    let (mut child, out) = unread(&h, Some("s1"));
    post_in(&h, "squads", "chief", "one");
    let mut line = String::new();
    BufReader::new(out).read_line(&mut line).unwrap();
    assert!(line.contains("one"), "{line}");
    let ended = ends_within(&mut child, BOUND);
    assert!(ended.expect("it kept listening").success());
    assert!(data(&h).join("push/s1.json").exists());
}
