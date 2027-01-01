//! `brain listen`: what brain's plugin starts in each Claude Code session. It hears the rooms its
//! session follows, one fenced line a post, and nothing while they are quiet.

use std::fs;
use std::io::{BufRead, BufReader};
use std::process::{Child, Stdio};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use brain_platform::clock::{Clock, SystemClock};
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

/// As `post_in`, made inside `session`, as a listener's own posts are.
fn post_from(h: &Home, session: &str, room: &str, author: &str, text: &str) {
    let out = h
        .command()
        .args(["--now", T, "room", "post", text, "--room", room])
        .args(["--as", author])
        .env("CLAUDE_CODE_SESSION_ID", session)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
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

/// A timed re-read would hear the post too, so a test of the event's wake names one past its wait.
const NO_REREAD: &[(&str, &str)] = &[("BRAIN_TEST_REREAD_MS", "60000")];

#[test]
fn a_post_in_a_followed_room_reaches_the_listener() {
    let h = home();
    follow(&h, "s1", "squads", "lane");
    hold(&h, "squads", "lane", "s1");
    // The room is there before the watch: a folder made while it is armed goes unheard.
    post_in(&h, "squads", "manager", "makes the room");
    let l = Listener::start(&h, Some("s1"), NO_REREAD);
    assert!(l.next(BOUND).unwrap().contains("makes the room"));
    let line = woken(
        &|d| l.next(d),
        &|t| post_in(&h, "squads", "manager", t),
        "first line\nsecond line",
        "first line",
    );
    assert!(line.starts_with("<post "), "{line}");
    assert!(line.contains("first line&#10;second line"), "{line}");
    post_in(&h, "board", "manager", "not followed");
    assert_eq!(l.next(QUIET), None);
}

/// As `follow`, for rooms whose posts are batched.
fn follow_batched(h: &Home, session: &str, rooms: &[&str], reader: &str) {
    let all = rooms.iter().map(
        |room| json!({"kind": "room", "room": room, "as": reader, "named": false, "batch_minutes": 1}),
    );
    follows(h, session, all.collect());
    for room in rooms {
        hold(h, room, reader, session);
    }
}

/// How long a test waits to be sure a batch holds.
const HELD: Duration = Duration::from_secs(4);

/// A post made now, or `back` seconds ago, so a batch still has time to run.
fn post_aged(h: &Home, room: &str, back: i64, args: &[&str]) {
    let at = (SystemClock.now() - jiff::SignedDuration::from_secs(back)).to_string();
    let base = [
        "--now", &at, "room", "post", "--room", room, "--as", "manager",
    ];
    h.run(&[&base[..], args].concat());
}

#[test]
fn a_listener_holds_a_status_post_until_one_is_due() {
    let h = home();
    follow_batched(&h, "s1", &["squads"], "lane");
    let l = Listener::start(&h, Some("s1"), &[]);
    post_aged(&h, "squads", 0, &["For lane: green", "--kind", "status"]);
    assert_eq!(l.next(HELD), None);
    post_aged(&h, "squads", 0, &["For lane: broken", "--kind", "red"]);
    assert!(l.next(BOUND).expect("the held post").contains("green"));
    assert!(l.next(BOUND).expect("the due post").contains("broken"));
}

#[test]
fn a_listener_counts_the_batch_in_minutes() {
    let h = home();
    follow_batched(&h, "s1", &["squads"], "lane");
    let l = Listener::start(&h, Some("s1"), &[("BRAIN_TEST_REREAD_MS", "600000")]);
    post_aged(&h, "squads", 45, &["For lane: a question"]);
    assert_eq!(l.next(HELD), None);
    assert!(
        l.next(BOUND)
            .expect("due a minute after it was made")
            .contains("a question")
    );
}

#[test]
fn a_batch_longer_than_the_flag_allows_is_held_for_an_hour_at_most() {
    let h = home();
    let room = json!({"kind": "room", "room": "squads", "as": "lane", "named": false,
        "batch_minutes": 600});
    follows(&h, "s1", vec![room].into());
    hold(&h, "squads", "lane", "s1");
    let l = Listener::start(&h, Some("s1"), &[]);
    post_aged(&h, "squads", 61 * 60, &["For lane: a question"]);
    assert!(l.next(BOUND).expect("past the hour").contains("a question"));
}

#[test]
fn a_lost_batched_follow_opens_no_gate() {
    let h = home();
    follow_batched(&h, "s1", &["squads", "board"], "lane");
    hold(&h, "squads", "lane", "s2");
    let l = Listener::start(&h, Some("s1"), &[("BRAIN_TEST_REREAD_MS", "500")]);
    post_aged(&h, "board", 0, &["For lane: green", "--kind", "status"]);
    // It names nobody, so brain copies it to no room this session still holds.
    post_aged(&h, "squads", 0, &["broken", "--kind", "red"]);
    assert_eq!(l.next(HELD), None);
}

#[test]
fn a_follow_written_before_the_listener_starts_is_heard() {
    let h = home();
    follow(&h, "s1", "squads", "lane");
    hold(&h, "squads", "lane", "s1");
    post_in(&h, "squads", "manager", "waiting already");
    let l = Listener::start(&h, Some("s1"), &[]);
    assert!(l.next(BOUND).unwrap().contains("waiting already"));
}

#[test]
fn a_follow_added_while_listening_is_heard() {
    let h = home();
    post_in(&h, "board", "manager", "makes the board");
    post_in(&h, "squads", "manager", "makes the room");
    follow(&h, "s1", "board", "lane");
    hold(&h, "board", "lane", "s1");
    hold(&h, "squads", "lane", "s1");
    let l = Listener::start(&h, Some("s1"), NO_REREAD);
    // A post its event woke says the watch is live, so the one write below has an event.
    woken(
        &|d| l.next(d),
        &|t| post_in(&h, "board", "manager", t),
        "the watch is live",
        "the watch is live",
    );
    // Written once, and nothing is posted until it is heard: only this write's own event can have
    // the post already in the room printed.
    let room = |name| json!({"kind": "room", "room": name, "as": "lane", "named": false});
    follows(&h, "s1", json!([room("board"), room("squads")]));
    assert!(
        hears(&l, "makes the room", 1, Instant::now() + BOUND),
        "the first write of the follows was not heard"
    );
    woken(
        &|d| l.next(d),
        &|t| post_in(&h, "squads", "manager", t),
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
    post_in(&h, "squads", "manager", "for the other");
    assert_eq!(l.next(QUIET), None);
    hold(&h, "squads", "lane", "s1");
    post_in(&h, "squads", "manager", "for me again");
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
    post_in(&h, "squads", "manager", "to the newest");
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
    post_from(&h, "s1", "squads", "lane", "my own");
    // The listener prints a read's posts before it marks them, and reads one batch at a time:
    // once a later batch is printed, the batch that held the reader's own post is marked.
    for after in ["one", "two"] {
        post_in(&h, "squads", "manager", after);
        let line = l.next(BOUND).expect("the later post reached the listener");
        assert!(line.contains(&format!(">{after}</post>")), "{line}");
    }
    assert_eq!(l.next(QUIET), None);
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
    post_in(&h, "squads", "manager", "still heard");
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
    post_in(&h, "squads", "manager", "too early");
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
            {"kind": "room", "room": "front-desk", "as": "office manager", "named": false},
            {"kind": "room", "room": "squads", "as": "om", "named": false},
        ]),
    );
    hold(&h, "front-desk", "office manager", "s1");
    hold(&h, "squads", "om", "s1");
    let l = Listener::start(&h, Some("s1"), &[]);
    post_from(&h, "s1", "squads", "om", "own in squads");
    post_in(&h, "front-desk", "om", "to the manager");
    let line = l.next(BOUND).expect("the front-desk post");
    assert!(line.contains("to the manager"), "{line}");
    assert_eq!(l.next(QUIET), None);
}

#[test]
fn a_followed_room_made_after_the_listener_starts_is_heard() {
    let h = home();
    follow(&h, "s1", "fresh", "lane");
    hold(&h, "fresh", "lane", "s1");
    let l = Listener::start(&h, Some("s1"), &[]);
    post_in(&h, "fresh", "manager", "first ever");
    assert!(l.next(BOUND).unwrap().contains("first ever"));
}

#[test]
fn a_quiet_followed_room_still_counts_as_read() {
    let h = home();
    post_in(&h, "squads", "manager", "make the room");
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
    post_in(&h, "squads", "manager", "nobody listens");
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
    post_in(&h, "squads", "manager", "once only");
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
    // Timed re-reads close together, so the post is heard however late the system reports it:
    // what this holds is that a join reaches a listener already running.
    let l = Listener::start(&h, Some("s1"), &[("BRAIN_TEST_REREAD_MS", "500")]);
    let (text, err) = server(&h, "s1").text("room_join", json!({"room": "squads"}));
    assert!(!err, "{text}");
    assert!(text.ends_with(JOINED), "{text}");
    assert!(!text.contains("room watch"), "{text}");
    post_in(&h, "squads", "manager", "pushed");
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
    post_in(&h, "squads", "manager", "to the successor");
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
fn a_join_refuses_a_batch_of_none_or_too_long() {
    let h = home();
    post_in(&h, "squads", "manager", "waiting");
    let refused = || {
        for minutes in [0, 61] {
            let (text, err) = server(&h, "s1").text(
                "room_join",
                json!({"room": "squads", "batch_minutes": minutes}),
            );
            assert!(err, "{minutes}: {text}");
            assert!(text.contains("batch_minutes is 1 to 60"), "{text}");
        }
        assert!(!data(&h).join("push/s1.json").exists());
        assert!(!watch_mark(&h, "squads", "lane").exists());
    };
    refused();
    let _l = Listener::start(&h, Some("s1"), &[]);
    refused();
    let (new, _) = server(&h, "s1").text("room_new", json!({"room": "squads"}));
    assert!(new.contains(">waiting</post>"), "{new}");
}

#[test]
fn a_join_with_a_batch_follows_in_batches() {
    let h = home();
    let _l = Listener::start(&h, Some("s1"), &[]);
    let (text, err) =
        server(&h, "s1").text("room_join", json!({"room": "squads", "batch_minutes": 60}));
    assert!(!err, "{text}");
    assert!(text.contains("Posts arrive in batches"), "{text}");
    assert!(text.contains("some wake nobody"), "{text}");
    assert!(!text.contains("Each new post now wakes"), "{text}");
    let all = fs::read_to_string(data(&h).join("push/s1.json")).unwrap();
    assert!(all.contains("\"batch_minutes\":60"), "{all}");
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
    post_in(&h, "squads", "manager", "after leaving");
    assert_eq!(l.next(QUIET), None);
    let (again, _) = m.text("room_leave", json!({"room": "squads"}));
    assert_eq!(again, "This session was not following squads.");
}

/// Whether `times` lines holding `want` are printed by `until`.
fn hears(l: &Listener, want: &str, times: usize, until: Instant) -> bool {
    let mut left = times;
    while left > 0 {
        match l.next(until.saturating_duration_since(Instant::now())) {
            Some(line) => left -= usize::from(line.contains(want)),
            None => return false,
        }
    }
    // A line already queued is taken with no time left, so one taken late is told apart here.
    Instant::now() <= until
}

/// How long the leave tests hold the follows file unwatched each time the watch is set.
const GAP: Duration = Duration::from_secs(4);
const GAP_MS: &str = "4000";

/// Joins squads as the lane, which will leave, and as a witness, which stays: a post heard once
/// was heard by the witness alone, and twice by a lane still followed too.
fn joins_both(m: &mut super::mcp::Mcp) {
    for reader in ["lane", "witness"] {
        let (text, err) = m.text("room_join", json!({"room": "squads", "as": reader}));
        assert!(!err, "{text}");
    }
}

/// Has the lane leave while the follows file is unwatched, and fails where it cannot prove that
/// it did. The gap should have begun by `begun`, and cannot end before `ends`.
fn leaves_in_the_gap(
    h: &Home,
    l: &Listener,
    m: &mut super::mcp::Mcp,
    begun: Instant,
    ends: Instant,
) -> Result<(), &'static str> {
    let middle = begun + ends.saturating_duration_since(begun) / 2;
    std::thread::sleep(middle.saturating_duration_since(Instant::now()));
    let from = Instant::now();
    let (left, _) = m.text("room_leave", json!({"room": "squads", "as": "lane"}));
    let done = Instant::now();
    assert_eq!(left, "Left squads.");
    // Nothing is read in the gap, so the witness prints this once it is over. The gap lasts at
    // least `GAP`, so it had begun by `GAP` before the line.
    post_in(h, "squads", "manager", "the gap is over");
    if !hears(l, "the gap is over", 1, Instant::now() + BOUND) {
        return Err("the witness did not hear the gap end");
    }
    let over = Instant::now();
    if over < ends || from + GAP < over {
        return Err("the leave may have come before the gap");
    }
    if done > ends {
        return Err("the leave may have come after the gap");
    }
    Ok(())
}

/// Posts once the lane has left, and holds that the witness alone hears it. Fails where the
/// witness has not heard it by `until`, when a re-read could have put a missed leave right.
fn only_the_witness_hears(h: &Home, l: &Listener, until: Instant) -> Result<(), &'static str> {
    post_in(h, "squads", "manager", "after leaving");
    if !hears(l, "after leaving", 1, until) {
        return Err("the witness did not hear the post after the leave in time");
    }
    while let Some(line) = l.next(QUIET) {
        assert!(
            !line.contains("after leaving"),
            "the lane still hears: {line}"
        );
    }
    Ok(())
}

/// Runs `attempt` until its leave is proven to have landed in the gap, as a slow machine can miss
/// it, and fails when none of three did: a pass without that proof would say nothing.
fn until_proven(attempt: impl Fn() -> Result<(), &'static str>) {
    let mut missed = Vec::new();
    while missed.len() < 3 {
        match attempt() {
            Ok(()) => return,
            Err(why) => missed.push(why),
        }
    }
    panic!("no attempt proved what it tests: {missed:?}");
}

#[test]
fn a_leave_while_the_watch_is_set_again_is_heard() {
    const REREAD: Duration = Duration::from_secs(9);
    let env = [
        ("BRAIN_TEST_REREAD_MS", "9000"),
        ("BRAIN_TEST_REARM_MS", GAP_MS),
    ];
    until_proven(|| {
        let h = home();
        // The room is there already: a post that makes it has the follows read again.
        post_in(&h, "squads", "manager", "makes the room");
        let mut m = server(&h, "s1");
        // The listener counts to its first re-read from before it first sets the watch, which
        // takes it a gap, and that is after `started` and a gap before `ready`.
        let started = Instant::now();
        let l = Listener::start(&h, Some("s1"), &env);
        let ready = Instant::now();
        joins_both(&mut m);
        post_in(&h, "squads", "manager", "joined");
        // Before the re-read, only the joins' own events can have the room heard.
        if !hears(&l, "joined", 2, started + REREAD) {
            return Err("the joins were not heard before the re-read");
        }
        leaves_in_the_gap(
            &h,
            &l,
            &mut m,
            ready + (REREAD - GAP),
            started + REREAD + GAP,
        )?;
        only_the_witness_hears(&h, &l, started + REREAD * 2)
    });
}

#[test]
fn a_leave_as_the_room_is_first_made_is_heard() {
    let env = [NO_REREAD[0], ("BRAIN_TEST_REARM_MS", GAP_MS)];
    until_proven(|| {
        let h = home();
        let mut m = server(&h, "s1");
        let l = Listener::start(&h, Some("s1"), &env);
        joins_both(&mut m);
        // The first post makes the rooms folder, so the watch is set again.
        let posting = Instant::now();
        post_in(&h, "squads", "manager", "first");
        leaves_in_the_gap(&h, &l, &mut m, Instant::now(), posting + GAP)?;
        only_the_witness_hears(&h, &l, Instant::now() + BOUND)
    });
}

#[test]
fn a_post_during_the_join_is_never_lost() {
    let h = home();
    let l = Listener::start(&h, Some("s1"), &[]);
    post_in(&h, "squads", "manager", "just before");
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
    post_in(&h, "alpha", "manager", "a");
    post_in(&h, "beta", "manager", "b");
    let l = Listener::start(&h, Some("s1"), &[]);
    assert!(l.next(BOUND).is_some());
    assert!(l.next(BOUND).is_some());
    // A file where the room's folder was cannot be read as a room.
    let beta = vault_rooms(&h).join("beta");
    fs::remove_dir_all(&beta).unwrap();
    fs::write(&beta, "not a room").unwrap();
    std::thread::sleep(Duration::from_millis(500));
    post_in(&h, "alpha", "manager", "still heard");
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
    post_in(&h, "other", "manager", "makes the rooms folder");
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
    post_in(&h, "other", "manager", "makes the rooms folder");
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
    post_in(&h, "squads", "manager", "makes the room");
    // Two readers of one room: a pass its event wakes reads the lane, then the witness.
    let both = json!([
        {"kind": "room", "room": "squads", "as": "lane", "named": false},
        {"kind": "room", "room": "squads", "as": "witness", "named": false},
    ]);
    follows(&h, "s1", both.clone());
    hold(&h, "squads", "lane", "s1");
    hold(&h, "squads", "witness", "s1");
    // No timed re-read comes inside the test, as one would print the post held back below.
    let l = Listener::start(&h, Some("s1"), &[("BRAIN_TEST_REREAD_MS", "600000")]);
    for _ in 0..2 {
        assert!(l.next(BOUND).unwrap().contains("makes the room"));
    }
    // A post made while the lane's mark is another's is left unread by the lane, and the witness
    // printing it says that its event is spent. Any later read of the lane would print it.
    hold(&h, "squads", "lane", "other");
    woken(
        &|d| l.next(d),
        &|t| post_in(&h, "squads", "manager", t),
        "held back",
        "held back",
    );
    // Past the follow-up read a change to the room's folder queues, two seconds on.
    assert_eq!(l.next(Duration::from_secs(3)), None);
    // Nothing watches the marks, so giving the lane back wakes nothing.
    hold(&h, "squads", "lane", "s1");
    follows(&h, "s2", json!([]));
    assert_eq!(
        l.next(Duration::from_secs(3)),
        None,
        "another session's file made it read again"
    );
    // The session's own file does wake it, so the quiet above was not a deaf watch.
    follows(&h, "s1", both);
    let line = l.next(BOUND).expect("its own file woke it");
    assert!(line.contains("held back"), "{line}");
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
    post_in(&h, "squads", "manager", "one");
    let mut line = String::new();
    BufReader::new(out).read_line(&mut line).unwrap();
    assert!(line.contains("one"), "{line}");
    let ended = ends_within(&mut child, BOUND);
    assert!(ended.expect("it kept listening").success());
    assert!(data(&h).join("push/s1.json").exists());
}

fn read_stamp(h: &Home, room: &str, reader: &str) -> std::path::PathBuf {
    watch_mark(h, room, reader).with_extension("read")
}

fn modified(at: &std::path::Path) -> std::time::SystemTime {
    fs::metadata(at).and_then(|m| m.modified()).unwrap()
}

#[test]
fn a_read_inside_the_stamp_window_writes_no_stamp() {
    let h = home();
    // The rooms folder exists at start, so the listener watches it whole. Beta's own folder is
    // never made: its creation could be replayed late by the operating system, queueing a
    // follow-up read of beta. Such a read is harmless here, as a read inside the stamp window
    // writes no stamp, which is what this test holds.
    fs::create_dir_all(vault_rooms(&h).join("alpha")).unwrap();
    follows(
        &h,
        "s1",
        json!([
            {"kind": "room", "room": "beta", "as": "lane", "named": false},
            {"kind": "room", "room": "alpha", "as": "lane", "named": false},
        ]),
    );
    hold(&h, "beta", "lane", "s1");
    hold(&h, "alpha", "lane", "s1");
    let l = Listener::start(&h, Some("s1"), &[]);
    // Once the listener has heard a post made after it started, what it was started with has
    // been taken in.
    post_in(&h, "alpha", "manager", "probe");
    assert!(
        l.next(BOUND)
            .expect("the probe was heard")
            .contains("probe")
    );
    let beta_before = modified(&read_stamp(&h, "beta", "lane"));
    std::thread::sleep(Duration::from_millis(1100));
    post_in(&h, "alpha", "manager", "only alpha");
    let line = l.next(BOUND).expect("alpha was heard");
    assert!(line.contains("only alpha"), "{line}");
    assert_eq!(
        modified(&read_stamp(&h, "beta", "lane")),
        beta_before,
        "a post in alpha restamped beta"
    );
}

#[test]
fn a_burst_in_one_room_throttles_read_stamp_writes() {
    let h = home();
    follow(&h, "s1", "squads", "lane");
    hold(&h, "squads", "lane", "s1");
    let l = Listener::start(&h, Some("s1"), &[]);
    let read = read_stamp(&h, "squads", "lane");
    let (before, text) = (modified(&read), fs::read_to_string(&read).unwrap());
    std::thread::sleep(Duration::from_millis(1100));
    for i in 0..5 {
        post_in(&h, "squads", "manager", &format!("burst {i}"));
    }
    for _ in 0..5 {
        assert!(l.next(BOUND).is_some());
    }
    assert_eq!(modified(&read), before, "a burst rewrote the read stamp");
    assert_eq!(fs::read_to_string(&read).unwrap(), text);
}

#[test]
fn two_readers_following_one_room_both_hear_a_post() {
    let h = home();
    fs::create_dir_all(vault_rooms(&h).join("squads")).unwrap();
    follows(
        &h,
        "s1",
        json!([
            {"kind": "room", "room": "squads", "as": "alpha", "named": false},
            {"kind": "room", "room": "squads", "as": "beta", "named": false},
        ]),
    );
    hold(&h, "squads", "alpha", "s1");
    hold(&h, "squads", "beta", "s1");
    let l = Listener::start(&h, Some("s1"), &[]);
    post_in(&h, "squads", "manager", "for both readers");
    for _ in 0..2 {
        let line = l.next(BOUND).expect("each reader heard the post");
        assert!(line.contains("for both readers"), "{line}");
    }
    for reader in ["alpha", "beta"] {
        let new = h.run(&["room", "new", "--room", "squads", "--as", reader]);
        assert!(new.contains("nothing new in squads"), "{new}");
    }
}

#[test]
fn a_new_room_created_after_startup_is_heard_alongside_existing_rooms() {
    let h = home();
    post_in(&h, "alpha", "manager", "seed");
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
    let l = Listener::start(&h, Some("s1"), &[]);
    assert!(l.next(BOUND).unwrap().contains("seed"));
    post_in(&h, "beta", "manager", "fresh sibling");
    let line = l.next(BOUND).expect("the new room was heard");
    assert!(line.contains("fresh sibling"), "{line}");
}

#[cfg(unix)]
#[test]
fn a_linked_room_beside_a_normal_room_is_refused_without_breaking_the_normal_room() {
    let h = home();
    post_in(&h, "alpha", "manager", "first");
    let away = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(away.path(), vault_rooms(&h).join("evil")).unwrap();
    follows(
        &h,
        "s1",
        json!([
            {"kind": "room", "room": "alpha", "as": "lane", "named": false},
            {"kind": "room", "room": "evil", "as": "lane", "named": false},
        ]),
    );
    hold(&h, "alpha", "lane", "s1");
    hold(&h, "evil", "lane", "s1");
    let l = Listener::start(&h, Some("s1"), &[]);
    assert!(l.next(BOUND).unwrap().contains("first"));
    assert!(l.said.contains("not hearing evil"), "{:?}", l.said);
    fs::write(away.path().join("20260101T000000Z-x.md"), "not heard").unwrap();
    assert_eq!(l.next(QUIET), None);
    post_in(&h, "alpha", "manager", "alpha still works");
    let line = l.next(BOUND).expect("the normal room was still heard");
    assert!(line.contains("alpha still works"), "{line}");
}

#[test]
fn recreating_rooms_folder_with_multiple_follows_resumes_all_rooms() {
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
    post_in(&h, "alpha", "manager", "alpha before");
    post_in(&h, "beta", "manager", "beta before");
    let l = Listener::start(&h, Some("s1"), &[]);
    assert!(l.next(BOUND).is_some());
    assert!(l.next(BOUND).is_some());
    fs::remove_dir_all(vault_rooms(&h)).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    post_in(&h, "beta", "manager", "beta after");
    post_in(&h, "alpha", "manager", "alpha after");
    let heard = [
        l.next(BOUND).expect("the first room was heard"),
        l.next(BOUND).expect("the second room was heard"),
    ];
    for text in ["alpha after", "beta after"] {
        assert!(heard.iter().any(|l| l.contains(text)), "{text}: {heard:?}");
    }
}

#[test]
fn unsettled_room_settles_while_another_room_is_busy() {
    let h = home();
    fs::create_dir_all(vault_rooms(&h).join("alpha")).unwrap();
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
    let l = Listener::start(&h, Some("s1"), &[]);
    // Only the settle timer can name this post before the minute's re-read.
    fs::write(
        vault_rooms(&h).join("alpha/20260101T000000Z-bad.md"),
        [0xff, 0xfe],
    )
    .unwrap();
    let t0 = Instant::now();
    let named = std::thread::scope(|s| {
        // Beta posts every 400 ms for seven seconds, so it is never quiet.
        s.spawn(|| {
            for i in 0..17 {
                post_in(&h, "beta", "manager", &format!("busy {i}"));
                std::thread::sleep(Duration::from_millis(400));
            }
        });
        let mut named = false;
        while t0.elapsed() < Duration::from_secs(6) && !named {
            named = l
                .next(Duration::from_millis(100))
                .is_some_and(|line| line.contains("unreadable="));
        }
        named
    });
    assert!(
        named,
        "alpha's unreadable post was not named while beta was busy"
    );
}

/// How many descriptors process `pid` holds open.
#[cfg(unix)]
fn open_descriptors(pid: u32) -> usize {
    if let Ok(dir) = fs::read_dir(format!("/proc/{pid}/fd")) {
        return dir.count();
    }
    let out = std::process::Command::new("lsof")
        .args(["-nP", "-p", &pid.to_string(), "-F", "f"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| {
            l.strip_prefix('f')
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        })
        .count()
}

/// The descriptors a listener of `count` followed rooms holds once each room's first read is done.
#[cfg(unix)]
fn descriptors_of_a_listener_of(count: usize) -> usize {
    let h = home();
    let rooms: Vec<String> = (0..count).map(|i| format!("room-{i:02}")).collect();
    let all: Vec<_> = rooms
        .iter()
        .map(|r| json!({"kind": "room", "room": r, "as": "lane", "named": false}))
        .collect();
    follows(&h, "s1", json!(all));
    for r in &rooms {
        hold(&h, r, "lane", "s1");
        post_in(&h, r, "manager", "one");
    }
    // No timed re-read: each one drops the watch and opens another, and on macOS the watch's own
    // descriptors come and go with it.
    let l = Listener::start(&h, Some("s1"), &[("BRAIN_TEST_REREAD_MS", "600000")]);
    // Each room's first read is done, and its descriptors closed, once its line is.
    for _ in 0..count {
        assert!(l.next(BOUND).is_some());
    }
    // A late report of what was made before the listener started opens the watch again, and its
    // descriptors go and come with it, so what the listener holds is the most seen over a while.
    (0..20)
        .map(|_| {
            std::thread::sleep(Duration::from_millis(100));
            open_descriptors(l.child.id())
        })
        .max()
        .unwrap()
}

/// What a listener holds does not grow with its rooms: a watch of each room's folder would add
/// one descriptor each. The few it holds either way differ by platform and runner.
#[cfg(unix)]
#[test]
fn a_listener_of_many_rooms_keeps_open_descriptors_bounded() {
    let few = descriptors_of_a_listener_of(2);
    let many = descriptors_of_a_listener_of(40);
    assert!(
        few > 0 && many <= few + 8,
        "{few} for 2 rooms, {many} for 40"
    );
}

#[cfg(unix)]
#[test]
fn a_linked_rooms_folder_is_not_heard() {
    let h = home();
    let away = tempfile::tempdir().unwrap();
    fs::create_dir(away.path().join("alpha")).unwrap();
    std::os::unix::fs::symlink(away.path(), vault_rooms(&h)).unwrap();
    follow(&h, "s1", "alpha", "lane");
    hold(&h, "alpha", "lane", "s1");
    let l = Listener::start(&h, Some("s1"), &[]);
    assert!(l.said.contains("not hearing alpha"), "{:?}", l.said);
    fs::write(
        away.path().join("alpha/20260101T000000Z-x.md"),
        "---\nid: x\n---\nnot heard",
    )
    .unwrap();
    assert_eq!(l.next(QUIET), None);
}

#[test]
fn a_rooms_folder_made_after_startup_is_heard() {
    let h = home();
    follow(&h, "s1", "alpha", "lane");
    hold(&h, "alpha", "lane", "s1");
    assert!(
        !vault_rooms(&h).exists(),
        "the rooms folder is there already"
    );
    let l = Listener::start(&h, Some("s1"), &[]);
    post_in(&h, "alpha", "manager", "first of the folder");
    let line = l.next(BOUND).expect("the post in the new folder was heard");
    assert!(line.contains("first of the folder"), "{line}");
}
