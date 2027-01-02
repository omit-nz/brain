//! `brain room watch`: a line a post as it lands, woken by the room folder's own events.

use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::process::{Child, ChildStderr, Stdio};
use std::sync::mpsc::Receiver;
use std::time::Duration;

use brain_platform::clock::{Clock, SystemClock};

use super::{Home, woken};

const T: &str = "2026-11-26T08:00:00Z";
/// What a loaded CI runner may take to wake a watch.
const BOUND: Duration = Duration::from_secs(20);

fn home() -> Home {
    let h = Home::new();
    h.init();
    h
}

fn post(h: &Home, author: &str, text: &str) {
    h.run(&["--now", T, "room", "post", text, "--as", author]);
}

fn put(h: &Home, name: &str, bytes: &[u8]) {
    let dir = h.vault.path().join("rooms/squads");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(name), bytes).unwrap();
}

struct Watch {
    child: Child,
    lines: Receiver<String>,
    err: BufReader<ChildStderr>,
    /// What it said on stderr before it said it was watching.
    said: String,
}

impl Watch {
    /// `brain room watch <args>`, once it says on stderr that it is watching.
    fn start(h: &Home, args: &[&str], env: &[(&str, &str)]) -> Watch {
        let mut child = h
            .command()
            .args(["room", "watch"])
            .args(args)
            .envs(env.iter().copied())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut err = BufReader::new(child.stderr.take().unwrap());
        let mut said = String::new();
        loop {
            let mut line = String::new();
            assert_ne!(err.read_line(&mut line).unwrap(), 0, "{said:?}");
            if line.starts_with("watching ") {
                break;
            }
            said += &line;
        }
        let out = BufReader::new(child.stdout.take().unwrap());
        let (tx, lines) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for l in out.lines() {
                if tx.send(l.unwrap()).is_err() {
                    break;
                }
            }
        });
        Watch {
            child,
            lines,
            err,
            said,
        }
    }

    fn next(&self, within: Duration) -> Option<String> {
        self.lines.recv_timeout(within).ok()
    }

    fn exits_within(&mut self, within: Duration) -> Option<std::process::ExitStatus> {
        let end = std::time::Instant::now() + within;
        while std::time::Instant::now() < end {
            if let Some(s) = self.child.try_wait().unwrap() {
                return Some(s);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        None
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn new_titles(h: &Home, reader: &str) -> String {
    h.run(&["room", "new", "--as", reader])
}

/// A timed re-read would hear the post too, so a test of the event's wake names one no
/// test lasts long enough to reach.
const NO_REREAD: &[(&str, &str)] = &[("BRAIN_TEST_REREAD_MS", "600000")];

/// The line of a post of `text`, made in the room `w` watches and heard by its event.
fn heard(h: &Home, w: &Watch, text: &str) -> String {
    woken(
        &|d| w.next(d),
        &|t| post(h, "writer", t),
        text,
        &format!(">{text}</post>"),
    )
}

/// A watch on a room that is there before it: a folder made while the watch is armed goes unheard.
fn watch_of_a_made_room(h: &Home) -> Watch {
    post(h, "writer", "makes the room");
    let w = Watch::start(h, &["--as", "reader"], NO_REREAD);
    assert!(w.next(BOUND).unwrap().contains(">makes the room</post>"));
    w
}

#[test]
fn a_watch_hears_a_post_as_it_lands() {
    let h = home();
    let w = watch_of_a_made_room(&h);
    let line = heard(&h, &w, "hello there");
    assert!(line.contains("author=\"writer\""), "{line}");
    assert!(line.contains(">hello there</post>"), "{line}");
}

/// A post that borrows the reader's name is not the reader's own unless it came from the
/// reader's session.
#[test]
fn a_post_signed_with_the_readers_name_from_another_session_wakes_it() {
    let h = home();
    let post_in = |session: &str, text: &str| {
        let out = h
            .command()
            .args(["--now", T, "room", "post", text, "--as", "lead"])
            .env("CLAUDE_CODE_SESSION_ID", session)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    };
    let w = Watch::start(
        &h,
        &["--as", "lead"],
        &[("CLAUDE_CODE_SESSION_ID", "aaaaaaaa-1")],
    );
    post_in("aaaaaaaa-1", "a post by the reader");
    post_in("bbbbbbbb-1", "b post from another session");
    let line = w.next(BOUND).expect("the post never arrived");
    assert!(
        line.contains(">b post from another session</post>"),
        "{line}"
    );
    assert!(line.contains("session=\"bbbbbbbb\""), "{line}");
}

/// A post with no session may come from anyone who unset the variable or wrote the file, so a
/// reader in a session is woken by it even under its own name.
#[test]
fn a_reader_in_a_session_is_woken_by_an_unstamped_post_that_carries_its_name() {
    let h = home();
    let w = Watch::start(
        &h,
        &["--as", "lead"],
        &[("CLAUDE_CODE_SESSION_ID", "aaaaaaaa-1")],
    );
    post(&h, "lead", "a post with no session");
    let line = w.next(BOUND).expect("the post never arrived");
    assert!(line.contains(">a post with no session</post>"), "{line}");
    assert!(line.contains("session=\"unstamped\""), "{line}");
}

/// With no session on either side the name alone says whose post it is, as it did before posts
/// were stamped.
#[test]
fn a_reader_with_no_session_skips_a_post_that_carries_its_name() {
    let h = home();
    let w = Watch::start(&h, &["--as", "lead"], &[]);
    post(&h, "lead", "a post by the reader");
    post(&h, "writer", "b post by someone else");
    let line = w.next(BOUND).expect("the post never arrived");
    assert!(line.contains(">b post by someone else</post>"), "{line}");
}

#[test]
fn a_deaf_watch_hears_nothing_until_its_reread() {
    let h = home();
    let deaf = Watch::start(
        &h,
        &["--as", "a"],
        &[
            ("BRAIN_TEST_DEAF_WATCH", "1"),
            ("BRAIN_TEST_REREAD_MS", "60000"),
        ],
    );
    post(&h, "writer", "one");
    assert_eq!(deaf.next(Duration::from_secs(5)), None, "it polled");
    let rereads = Watch::start(
        &h,
        &["--as", "b"],
        &[
            ("BRAIN_TEST_DEAF_WATCH", "1"),
            ("BRAIN_TEST_REREAD_MS", "500"),
        ],
    );
    post(&h, "writer", "two");
    let mut got = Vec::new();
    while got.len() < 2 {
        got.push(rereads.next(BOUND).expect("the re-read never came"));
    }
    assert!(got[1].contains(">two</post>"), "{got:?}");
}

/// A post made as a watch comes up, that no event wakes it for, is read soon and not a minute on.
#[test]
fn a_watch_with_no_event_for_a_new_post_reads_it_within_seconds() {
    let h = home();
    let w = Watch::start(&h, &["--as", "a"], &[("BRAIN_TEST_DEAF_WATCH", "1")]);
    post(&h, "writer", "just after");
    let line = w
        .next(Duration::from_secs(10))
        .expect("it waited for the minute");
    assert!(line.contains(">just after</post>"), "{line}");
}

/// A session that ends leaves its background shell to launchd, and a `--once` watch waits on
/// for ever. With its parent gone it exits on its next tick after its first read.
#[cfg(unix)]
#[test]
fn a_once_watch_exits_when_its_parent_is_gone() {
    let h = home();
    let watch = h.command();
    let mut shell = std::process::Command::new("sh");
    shell
        .arg("-c")
        .arg(r#""$@" >/dev/null 2>&1 & echo $!; wait"#)
        .arg("sh")
        .arg(watch.get_program())
        .args(["room", "watch", "--as", "orphan", "--once"])
        .current_dir(watch.get_current_dir().unwrap())
        .env("BRAIN_TEST_REREAD_MS", "300")
        .stdout(Stdio::piped());
    for (key, value) in watch.get_envs() {
        match value {
            Some(v) => shell.env(key, v),
            None => shell.env_remove(key),
        };
    }
    let mut shell = shell.spawn().unwrap();
    let mut pid = String::new();
    BufReader::new(shell.stdout.take().unwrap())
        .read_line(&mut pid)
        .unwrap();
    assert!(!pid.trim().is_empty(), "the shell named no watch");
    let alive = || {
        std::process::Command::new("kill")
            .args(["-0", pid.trim()])
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success()
    };
    // Past the first read, in the wait it never leaves.
    std::thread::sleep(Duration::from_millis(1500));
    assert!(alive(), "the watch ended with its parent still there");
    shell.kill().unwrap();
    shell.wait().unwrap();
    let end = std::time::Instant::now() + BOUND;
    while alive() && std::time::Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50));
    }
    let outlived = alive();
    // An orphan the old code leaves is stopped before the verdict, so a red run leaks none.
    let _ = std::process::Command::new("kill").arg(pid.trim()).status();
    assert!(!outlived, "the watch outlived its parent");
}

/// A watch that cannot start is said once, and the timed re-read carries on alone.
#[test]
fn a_watch_that_cannot_start_goes_on_reading_by_the_clock() {
    let h = home();
    post(&h, "writer", "before");
    let mut w = Watch::start(
        &h,
        &["--as", "a"],
        &[
            ("BRAIN_TEST_WATCH_FAILS", "1"),
            ("BRAIN_TEST_REREAD_MS", "300"),
        ],
    );
    assert!(
        w.next(BOUND)
            .expect("the first read")
            .contains(">before</post>")
    );
    post(&h, "writer", "after");
    assert!(
        w.next(BOUND)
            .expect("the re-read")
            .contains(">after</post>")
    );
    assert_eq!(w.exits_within(Duration::from_millis(500)), None, "it ended");
    assert_eq!(w.said.matches("could not watch").count(), 1, "{}", w.said);
}

/// A watcher that cannot be made at all (Linux out of inotify instances) is said once, and the
/// timed re-read carries on alone.
#[test]
fn a_watcher_that_cannot_be_made_goes_on_reading_by_the_clock() {
    let h = home();
    post(&h, "writer", "before");
    let mut w = Watch::start(
        &h,
        &["--as", "a"],
        &[
            ("BRAIN_TEST_NO_WATCHER", "1"),
            ("BRAIN_TEST_REREAD_MS", "300"),
        ],
    );
    assert!(
        w.next(BOUND)
            .expect("the first read")
            .contains(">before</post>")
    );
    post(&h, "writer", "after");
    assert!(
        w.next(BOUND)
            .expect("the re-read")
            .contains(">after</post>")
    );
    assert_eq!(w.exits_within(Duration::from_millis(500)), None, "it ended");
    assert_eq!(
        w.said.matches("could not open a watch").count(),
        1,
        "{}",
        w.said
    );
}

/// Events that never stop, from a room nobody follows, must not hold the clock off: a post a
/// deaf watch can only find by its re-read is still found.
#[test]
fn a_flood_of_events_does_not_hold_the_re_read_off() {
    let h = home();
    let flood = h.vault.path().join("rooms/noise");
    fs::create_dir_all(&flood).unwrap();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let writers: Vec<_> = (0..4)
        .map(|t| {
            let stop = stop.clone();
            let flood = flood.clone();
            std::thread::spawn(move || {
                let mut n = 0u64;
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    let _ = fs::write(flood.join(format!(".scratch-{t}-{}", n % 8)), n.to_string());
                    n += 1;
                }
            })
        })
        .collect();
    let w = Watch::start(
        &h,
        &["--as", "a"],
        &[
            ("BRAIN_TEST_DEAF_WATCH", "1"),
            ("BRAIN_TEST_REREAD_MS", "500"),
            ("BRAIN_TEST_EVENT_MS", "20"),
        ],
    );
    post(&h, "writer", "through the flood");
    let got = w.next(BOUND);
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    for w in writers {
        w.join().unwrap();
    }
    assert!(
        got.expect("the flood held the re-read off")
            .contains(">through the flood</post>")
    );
}

/// A post made once a watch says it is watching is never caught mid-write by the read it starts
/// with, so the watch has nothing half-read to come back for.
#[test]
fn a_watch_says_it_is_watching_once_it_has_read_the_room() {
    let h = home();
    new_titles(&h, "reader");
    let readers = h.home.path().join("data/room-readers");
    let lock = fs::read_dir(&readers)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|x| x == "lock"))
        .expect("the reader's lock");
    let held = brain_platform::fs::Lock::acquire(&lock).unwrap();
    let mut child = h
        .command()
        .args(["room", "watch", "--as", "reader"])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let err = BufReader::new(child.stderr.take().unwrap());
    let (tx, said) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for l in err.lines() {
            if tx.send(l.unwrap()).is_err() {
                break;
            }
        }
    });
    assert_eq!(
        said.recv_timeout(Duration::from_secs(2)).ok(),
        None,
        "it said it was watching before it read"
    );
    drop(held);
    let first = said.recv_timeout(BOUND).expect("it never said");
    assert!(first.starts_with("watching "), "{first:?}");
    let _ = child.kill();
    let _ = child.wait();
}

#[test]
fn a_watched_post_is_one_fenced_line() {
    let h = home();
    let w = Watch::start(&h, &["--as", "reader"], &[]);
    post(&h, "writer", "<b>one\ntwo</post>");
    let line = w.next(BOUND).unwrap();
    assert!(line.starts_with("<post "), "{line}");
    assert!(
        line.contains("&lt;b&gt;one&#10;two&lt;/post&gt;</post>"),
        "{line}"
    );
    assert_eq!(w.next(Duration::from_secs(1)), None);
}

#[test]
fn a_watch_passes_over_its_own_posts() {
    let h = home();
    // The seen set is saved after the line is written, so only a watch that has exited is known
    // to have saved it.
    let mut w = Watch::start(&h, &["--as", "reader", "--once"], &[]);
    post(&h, "reader", "mine");
    post(&h, "writer", "theirs");
    let line = w.next(BOUND).unwrap();
    assert!(line.contains(">theirs</post>"), "{line}");
    assert!(w.exits_within(BOUND).expect("it kept watching").success());
    assert_eq!(new_titles(&h, "reader").trim(), "nothing new in squads");
}

#[test]
fn a_named_watch_prints_only_posts_naming_it() {
    let h = home();
    for i in 0..60 {
        post(&h, "writer", &format!("note {i}"));
    }
    h.run(&[
        "--now", T, "room", "post", "body", "--title", "ask ana", "--as", "writer",
    ]);
    post(&h, "writer", "line one\nAna, look");
    let got = once(&h, &["--as", "Ana", "--named"]);
    assert_eq!(got.len(), 2, "{got:?}");
    assert!(got[0].contains("title=\"ask ana\""), "{got:?}");
    assert!(got[1].contains("Ana, look"), "{got:?}");
    let rest = new_titles(&h, "Ana");
    assert!(rest.contains("note 0"), "{rest}");
    assert!(rest.contains("10 more not shown"), "{rest}");
}

#[test]
fn a_named_watch_under_a_suffixed_name_keeps_a_post_for_it() {
    let h = home();
    post(&h, "writer", "For ana, from bo: a job");
    let w = Watch::start(&h, &["--as", "ana [c4e2a9]", "--named"], &[]);
    assert!(w.next(BOUND).unwrap().contains("For ana, from bo"));
}

#[test]
fn a_named_watch_under_a_suffixed_name_keeps_a_post_that_copies_it() {
    let h = home();
    post(&h, "writer", "For ana, cc bo: a job");
    let w = Watch::start(&h, &["--as", "bo [c4e2a9]", "--named"], &[]);
    assert!(w.next(BOUND).unwrap().contains("For ana, cc bo"));
}

#[test]
fn a_named_watch_keeps_a_slip_for_an_earlier_session_of_its_name() {
    let h = home();
    put(
        &h,
        "20261206T072436Z-slip.md",
        b"---\nid: 0193a000-0000-7000-8000-000000000001\nauthor: brain\nslip_of: 0193a000-0000-7000-8000-000000000002\nowes: ana\n---\nSlip: bo [c4e2a9] asked ana in lane-bo at 2026-12-06T05:13:42Z, and ana has not been shown it.\n",
    );
    let w = Watch::start(&h, &["--as", "bo [d1e2f3]", "--named"], &[]);
    assert!(
        w.next(BOUND)
            .unwrap()
            .contains("Slip: bo [c4e2a9] asked ana")
    );
}

#[test]
fn a_named_watch_whose_name_is_only_a_suffix_keeps_no_slip() {
    let h = home();
    put(
        &h,
        "20261206T072436Z-slip.md",
        b"---\nid: 0193a000-0000-7000-8000-000000000001\nauthor: brain\nslip_of: 0193a000-0000-7000-8000-000000000002\nowes: ana\n---\nSlip: bo [c4e2a9] asked ana in lane-bo at 2026-12-06T05:13:42Z, and ana has not been shown it.\n",
    );
    let w = Watch::start(&h, &["--as", "[d1e2f3]", "--named"], &[]);
    assert_eq!(w.next(Duration::from_secs(2)), None);
}

/// A slip is written as `brain`, which is no session's own post, even one that reads as `brain`.
#[test]
fn a_watch_as_brain_hears_a_slip_that_names_it_and_no_other() {
    let h = home();
    put(
        &h,
        "20261206T072436Z-other.md",
        b"---\nid: 0193a000-0000-7000-8000-000000000001\nauthor: brain\nslip_of: 0193a000-0000-7000-8000-000000000002\nowes: ana\n---\nSlip: bo asked ana in lane-bo at 2026-12-06T05:13:42Z, and ana has not been shown it.\n",
    );
    put(
        &h,
        "20261206T072437Z-mine.md",
        b"---\nid: 0193a000-0000-7000-8000-000000000003\nauthor: brain\nslip_of: 0193a000-0000-7000-8000-000000000004\nowes: ana\n---\nSlip: brain asked ana in lane-brain at 2026-12-06T05:13:42Z, and ana has not been shown it.\n",
    );
    let w = Watch::start(&h, &["--as", "brain", "--named"], &[]);
    let line = w.next(BOUND).expect("its own slip was not printed");
    assert!(line.contains("Slip: brain asked ana"), "{line}");
    assert_eq!(w.next(Duration::from_secs(1)), None);
}

/// A watch keeps what it printed, as any read does: the copy may be gone before the next tick.
#[test]
fn a_copy_a_watch_printed_and_since_deleted_raises_no_slip() {
    let h = home();
    let now = SystemClock.now();
    let ago = |hours: i64| (now - jiff::SignedDuration::from_hours(hours)).to_string();
    let at = |t: &str, args: &[&str]| h.run(&[&["--now", t], args].concat());
    at(&ago(2), &["unread-asks", "tick"]);
    let ana = ["--room", "lane-ana", "--as", "ana"];
    at(&ago(1), &[&["room", "post", "up"][..], &ana].concat());
    at(&ago(1), &[&["room", "new"][..], &ana].concat());
    let asked = at(
        &ago(1),
        &[
            "room",
            "post",
            "--room",
            "lane-bo",
            "--as",
            "bo",
            "For ana: the export is in.",
        ],
    );
    assert!(asked.contains("copied to lane-ana"), "{asked}");
    let mut w = Watch::start(&h, &["--room", "lane-ana", "--as", "ana", "--once"], &[]);
    assert!(w.next(BOUND).unwrap().contains("the export is in"));
    assert!(w.exits_within(BOUND).expect("it kept watching").success());
    for entry in fs::read_dir(h.vault.path().join("rooms/lane-ana")).unwrap() {
        let path = entry.unwrap().path();
        if fs::read_to_string(&path).unwrap().contains("copy_of: ") {
            fs::remove_file(path).unwrap();
        }
    }
    let tick = at(&ago(-3), &["unread-asks", "tick"]);
    assert_eq!(tick.trim(), "0 unread asks posted");
}

#[test]
fn a_watch_given_one_kind_gives_the_posts_with_no_kind_or_an_unknown_one_only_if_it_is_ask() {
    let h = home();
    post(&h, "writer", "no kind");
    put(
        &h,
        "20261126T080001Z-odd.md",
        b"---\nid: a\nroom: squads\nauthor: w\nposted: 2026-11-26T08:00:01Z\ntitle: Odd\npost_kind: urgent\n---\nodd kind\n",
    );
    h.run(&[
        "--now", T, "room", "post", "marker", "--as", "writer", "--kind", "status",
    ]);
    let status = once(&h, &["--as", "status-reader", "--kind", "status"]);
    assert_eq!(status.len(), 1, "{status:?}");
    assert!(status[0].contains(">marker</post>"), "{status:?}");
    let asks = once(&h, &["--as", "ask-reader", "--kind", "ask"]);
    let text = asks.join("\n");
    assert!(
        text.contains(">no kind</post>") && text.contains(">odd kind</post>"),
        "{asks:?}"
    );
}

#[test]
fn an_ask_passed_over_for_its_kind_is_not_shown_and_leaves_no_unread_ask_record() {
    let h = home();
    h.run(&[
        "--now",
        T,
        "room",
        "post",
        "For reader: routine",
        "--as",
        "writer",
        "--kind",
        "status",
    ]);
    post(&h, "writer", "marker");
    let got = once(&h, &["--as", "reader", "--kind", "ask"]);
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(got[0].contains(">marker</post>"), "{got:?}");
    assert_eq!(asks_shown(&h), 0, "an ask never given was not shown");
    assert_eq!(new_titles(&h, "reader").trim(), "nothing new in squads");
}

#[test]
fn an_empty_post_is_read_again_once_written() {
    let h = home();
    let w = Watch::start(&h, &["--as", "reader"], &[]);
    put(&h, "20260101T000001Z-late.md", b"");
    assert_eq!(w.next(Duration::from_secs(2)), None);
    put(&h, "20260101T000001Z-late.md", b"late words\n");
    assert!(w.next(BOUND).unwrap().contains("late words"));
}

/// A room made between the watch looking for it and the folder above it being watched has no event
/// to announce it. The gap is held open here: the rooms folder, the room and its post are made
/// while the first arming waits, so only the look after the vault is watched can find them; the
/// post's later words must still wake the watch.
#[test]
fn a_room_made_while_its_folder_is_being_armed_is_heard() {
    let h = home();
    let rooms = h.vault.path().join("rooms");
    let _ = fs::remove_dir_all(&rooms);
    let squad = rooms.join("squads");
    let made = std::thread::spawn(move || {
        // Past the process start and the first look, and well inside the gap.
        std::thread::sleep(Duration::from_millis(1500));
        fs::create_dir_all(&squad).unwrap();
        fs::write(squad.join("20260101T000001Z-late.md"), b"").unwrap();
    });
    let w = Watch::start(
        &h,
        &["--as", "reader"],
        &[("BRAIN_TEST_ARM_GAP_MS", "3000")],
    );
    made.join().unwrap();
    // Past the arming, which reads the post empty and already settled, so nothing re-reads soon.
    std::thread::sleep(Duration::from_secs(5));
    put(&h, "20260101T000001Z-late.md", b"late words\n");
    assert!(
        w.next(BOUND)
            .expect("the room was never watched")
            .contains("late words")
    );
}

#[test]
fn a_once_watch_exits_after_printing() {
    let h = home();
    let mut w = Watch::start(&h, &["--as", "reader", "--once"], &[]);
    post(&h, "writer", "go");
    assert!(w.next(BOUND).unwrap().contains(">go</post>"));
    assert!(w.exits_within(BOUND).expect("it kept watching").success());
}

#[test]
fn a_newer_watch_takes_over() {
    let h = home();
    let mut a = Watch::start(&h, &["--as", "reader"], &[]);
    let b = Watch::start(&h, &["--as", "reader"], &[]);
    post(&h, "writer", "for b");
    assert!(b.next(BOUND).unwrap().contains(">for b</post>"));
    assert!(
        a.exits_within(BOUND)
            .expect("the older watch stayed")
            .success()
    );
    assert_eq!(a.next(Duration::from_millis(100)), None);
    let mut why = String::new();
    a.err.read_line(&mut why).unwrap();
    assert!(why.contains("a newer watch"), "{why:?}");
}

/// `brain room watch <args>` whose output nobody reads, once it says it is watching.
fn unread(h: &Home, args: &[&str], env: &[(&str, &str)]) -> (Child, std::process::ChildStdout) {
    let mut child = h
        .command()
        .args(["room", "watch"])
        .args(args)
        .envs(env.iter().copied())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut first = String::new();
    BufReader::new(child.stderr.take().unwrap())
        .read_line(&mut first)
        .unwrap();
    assert!(first.starts_with("watching "), "{first:?}");
    let out = child.stdout.take().unwrap();
    (child, out)
}

#[test]
fn a_stuck_watch_holds_up_no_newer_one() {
    let h = home();
    let (mut stuck, _full) = unread(&h, &["--as", "reader"], &[]);
    let big = "x".repeat(3000);
    for i in 0..60 {
        put(&h, &format!("20260101T0000{i:02}Z-big.md"), big.as_bytes());
    }
    std::thread::sleep(Duration::from_secs(1));
    let w = Watch::start(&h, &["--as", "reader"], &[]);
    post(&h, "writer", "after");
    let end = std::time::Instant::now() + BOUND;
    let mut heard = false;
    while let Some(line) = w.next(end.saturating_duration_since(std::time::Instant::now())) {
        if line.contains(">after</post>") {
            heard = true;
            break;
        }
    }
    let _ = stuck.kill();
    let _ = stuck.wait();
    assert!(heard, "the newer watch waited on the stuck one");
}

#[cfg(unix)]
#[test]
fn a_reader_gone_while_idle_ends_the_watch() {
    let h = home();
    let (mut child, out) = unread(&h, &["--as", "reader"], &[("BRAIN_TEST_REREAD_MS", "300")]);
    drop(out);
    let end = std::time::Instant::now() + BOUND;
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break Some(s);
        }
        if std::time::Instant::now() > end {
            let _ = child.kill();
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(status.expect("it kept watching").success());
}

#[test]
fn a_removed_room_stays_removed() {
    let h = home();
    post(&h, "writer", "makes the room");
    let _w = Watch::start(&h, &["--as", "reader"], &[]);
    let room = h.vault.path().join("rooms/squads");
    fs::remove_dir_all(&room).unwrap();
    std::thread::sleep(Duration::from_secs(2));
    assert!(!room.exists(), "the watch made the room again");
}

#[test]
fn a_restarted_watch_leaves_a_removed_room_removed() {
    let h = home();
    post(&h, "writer", "one");
    let room = h.vault.path().join("rooms/squads");
    fs::remove_dir_all(&room).unwrap();
    let w = Watch::start(&h, &["--as", "reader"], &[]);
    std::thread::sleep(Duration::from_secs(1));
    assert!(!room.exists(), "the watch made the room again");
    post(&h, "writer", "two");
    assert!(w.next(BOUND).unwrap().contains(">two</post>"));
}

#[test]
fn a_room_removed_and_made_over_and_over_keeps_its_watch() {
    let h = home();
    let mut w = Watch::start(&h, &["--as", "reader"], &[("BRAIN_TEST_REREAD_MS", "50")]);
    let room = h.vault.path().join("rooms/squads");
    let end = std::time::Instant::now() + Duration::from_secs(5);
    while std::time::Instant::now() < end {
        let _ = fs::create_dir_all(&room);
        let _ = fs::remove_dir_all(&room);
    }
    if let Some(status) = w.exits_within(Duration::from_millis(100)) {
        let mut why = String::new();
        w.err.read_to_string(&mut why).unwrap();
        panic!("the watch ended, {status}: {why}");
    }
    post(&h, "writer", "still here");
    assert!(w.next(BOUND).unwrap().contains(">still here</post>"));
}

#[test]
fn a_rooms_folder_made_again_is_still_heard() {
    let h = home();
    let w = watch_of_a_made_room(&h);
    heard(&h, &w, "one");
    fs::remove_dir_all(h.vault.path().join("rooms")).unwrap();
    heard(&h, &w, "two");
}

#[test]
fn a_room_moved_away_and_made_again_is_still_heard() {
    let h = home();
    let w = watch_of_a_made_room(&h);
    let room = h.vault.path().join("rooms/squads");
    fs::rename(&room, h.vault.path().join("rooms/old")).unwrap();
    heard(&h, &w, "after the move");
}

#[test]
fn an_unreadable_post_dated_ahead_is_still_named() {
    let h = home();
    put(&h, "20260101T000000Z-bad.md", &[0xff, 0xfe]);
    let now = brain_platform::clock::Clock::now(&brain_platform::clock::SystemClock);
    let ahead = std::time::SystemTime::from(now) + Duration::from_secs(3600);
    fs::File::options()
        .write(true)
        .open(h.vault.path().join("rooms/squads/20260101T000000Z-bad.md"))
        .unwrap()
        .set_modified(ahead)
        .unwrap();
    let w = Watch::start(&h, &["--as", "reader"], &[]);
    assert!(w.next(BOUND).unwrap().contains("unreadable="));
}

#[test]
fn a_watch_taken_over_mid_drain_stops_printing() {
    let h = home();
    let big = "x".repeat(3000);
    for i in 0..60 {
        put(&h, &format!("20260101T0000{i:02}Z-big.md"), big.as_bytes());
    }
    // Its pipe fills a few posts in, and it waits there until the newer watch has its mark.
    let (mut old, full) = unread(&h, &["--as", "reader"], &[]);
    std::thread::sleep(Duration::from_secs(1));
    let _new = Watch::start(&h, &["--as", "reader"], &[]);
    let printed = BufReader::new(full).lines().count();
    // Under a page of 50: the line check stops it, not only the read check.
    assert!(printed < 50, "the older watch printed {printed}");
    assert!(old.wait().unwrap().success());
}

#[test]
fn a_room_made_again_is_still_heard() {
    let h = home();
    let w = watch_of_a_made_room(&h);
    heard(&h, &w, "one");
    fs::remove_dir_all(h.vault.path().join("rooms/squads")).unwrap();
    heard(&h, &w, "two");
}

#[test]
fn a_post_written_in_two_parts_arrives_whole() {
    let h = home();
    let w = Watch::start(&h, &["--as", "reader"], &[("BRAIN_TEST_REREAD_MS", "300")]);
    put(&h, "20260101T000000Z-half.md", b"---\ntitle: half\n");
    std::thread::sleep(Duration::from_secs(1));
    put(
        &h,
        "20260101T000000Z-half.md",
        b"---\ntitle: half\n---\nwhole words\n",
    );
    let line = w.next(BOUND).unwrap();
    assert!(line.contains("whole words"), "{line}");
}

#[cfg(unix)]
#[test]
fn a_post_name_holding_a_newline_is_passed_over() {
    let h = home();
    put(&h, "20260101T000000Z-a\nb.md", b"split name\n");
    put(&h, "20260101T000001Z-ok.md", b"plain name\n");
    let w = Watch::start(&h, &["--as", "reader"], &[]);
    assert!(w.next(BOUND).unwrap().contains("plain name"));
    post(&h, "writer", "after");
    assert!(w.next(BOUND).unwrap().contains(">after</post>"));
    assert_eq!(w.next(Duration::from_secs(1)), None);
}

#[test]
fn a_closed_reader_ends_the_watch() {
    let h = home();
    let (mut child, out) = unread(&h, &["--as", "reader"], &[]);
    drop(out);
    post(&h, "writer", "one");
    let end = std::time::Instant::now() + BOUND;
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break Some(s);
        }
        if std::time::Instant::now() > end {
            let _ = child.kill();
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(status.expect("it kept watching").success());
    assert!(
        new_titles(&h, "reader").contains("one"),
        "the post met the closed pipe and was lost"
    );
}

#[test]
fn a_burst_prints_every_post_once_in_order() {
    let h = home();
    let mut names: Vec<String> = (0..120)
        .map(|i| format!("20260101T{:02}{:02}00Z-p.md", i / 60, i % 60))
        .collect();
    names.push("20260101T030000Z-x.md".into());
    names.push("20260101T030000Z-x-1.md".into());
    for n in &names {
        put(&h, n, format!("{n}\n").as_bytes());
    }
    let w = Watch::start(&h, &["--as", "reader"], &[]);
    let got: Vec<String> = (0..names.len()).map(|_| w.next(BOUND).unwrap()).collect();
    for (line, name) in got.iter().zip(&names) {
        assert!(
            line.contains(&format!(">{name}</post>")),
            "{line} for {name}"
        );
    }
    assert_eq!(w.next(Duration::from_secs(1)), None);
}

#[test]
fn an_unreadable_post_is_fenced_and_the_watch_goes_on() {
    let h = home();
    put(&h, "20260101T000000Z-bad.md", &[0xff, 0xfe]);
    let w = Watch::start(&h, &["--as", "reader"], &[]);
    assert!(w.next(BOUND).unwrap().contains("unreadable="));
    post(&h, "writer", "after");
    assert!(w.next(BOUND).unwrap().contains(">after</post>"));
}

#[cfg(unix)]
#[test]
fn a_watch_refuses_a_linked_room() {
    let h = home();
    let elsewhere = tempfile::tempdir().unwrap();
    fs::create_dir_all(h.vault.path().join("rooms")).unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), h.vault.path().join("rooms/squads")).unwrap();
    let out = h
        .brain()
        .args(["room", "watch", "--as", "reader"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
}

#[test]
fn a_watch_refuses_a_bad_room_name() {
    let h = home();
    let out = h
        .brain()
        .args(["room", "watch", "--room", "../x", "--as", "reader"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(!h.vault.path().join("rooms").exists());
}

/// The time each `.read` stamp under the data folder holds.
fn stamps(h: &Home) -> Vec<String> {
    let readers = h.home.path().join("data/room-readers");
    let mut out: Vec<String> = fs::read_dir(&readers)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "read"))
        // The watch replaces its stamp as it goes, and Windows refuses an open mid-replace.
        .filter_map(|p| fs::read_to_string(p).ok())
        .map(|t| t.lines().next().unwrap().to_string())
        .collect();
    out.sort();
    out
}

#[test]
fn an_open_watch_keeps_its_reader_stamped() {
    let h = home();
    let _w = Watch::start(&h, &["--as", "reader"], &[("BRAIN_TEST_REREAD_MS", "200")]);
    let first = stamps(&h);
    assert_eq!(first.len(), 1, "{first:?}");
    let end = std::time::Instant::now() + BOUND;
    // One stamp, and a new one: a read that lost the race above is not a new stamp.
    while !matches!(stamps(&h), now if now.len() == 1 && now != first) {
        assert!(
            std::time::Instant::now() < end,
            "the watch never read again"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn post_in(h: &Home, room: &str, text: &str) {
    h.run(&[
        "--now", T, "room", "post", text, "--room", room, "--as", "writer",
    ]);
}

/// What `brain room watch <args> --once` prints before it stops.
fn once(h: &Home, args: &[&str]) -> Vec<String> {
    let mut w = Watch::start(h, &[args, &["--once"]].concat(), &[]);
    let status = w.exits_within(BOUND).expect("--once never stopped");
    assert!(status.success(), "{status:?}");
    w.lines.iter().collect()
}

/// Every file of what readers have seen and hold, with its bytes.
fn reader_state(h: &Home) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<(String, Vec<u8>)> = ["rooms", "room-readers"]
        .iter()
        .flat_map(|d| fs::read_dir(h.home.path().join("data").join(d)))
        .flatten()
        .map(|e| e.unwrap().path())
        // A write in flight is a `.brain-` file until it is renamed: gone by the time it is read.
        .filter(|path| {
            !path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(".brain-")
        })
        .map(|path| {
            let bytes = fs::read(&path).unwrap();
            (path.display().to_string(), bytes)
        })
        .collect();
    files.sort();
    files
}

fn asks_shown(h: &Home) -> usize {
    let data = h.home.path().join("data");
    let activity = brain_index::activity::Activity::open(&data).unwrap();
    activity.shown().unwrap().len()
}

/// What readers keep, bar the time each live reader last stamped itself: a watch that is still
/// running stamps `.read` with the clock on every read, so its bytes change when the second turns.
fn without_stamps(mut files: Vec<(String, Vec<u8>)>) -> Vec<(String, Vec<u8>)> {
    for (path, bytes) in &mut files {
        if path.ends_with(".read") {
            bytes.clear();
        }
    }
    files
}

fn kept_state(h: &Home) -> Vec<(String, Vec<u8>)> {
    without_stamps(reader_state(h))
}

#[test]
fn a_stamp_a_second_later_or_a_write_in_flight_is_not_a_change_in_what_a_reader_keeps() {
    let h = home();
    post(&h, "writer", "For reader: one");
    let _ = once(&h, &["--as", "reader"]);
    let before = reader_state(&h);
    let stamp = before
        .iter()
        .find(|(p, _)| p.ends_with(".read"))
        .expect("a read leaves its stamp")
        .0
        .clone();
    let text = fs::read_to_string(&stamp).unwrap();
    // The stamp is `YYYY-MM-DDTHH:MM:SSZ` then the room and the reader: move its seconds.
    let seconds = if &text[17..19] == "58" { "57" } else { "58" };
    fs::write(&stamp, format!("{}{seconds}{}", &text[..17], &text[19..])).unwrap();
    assert_ne!(reader_state(&h), before);
    assert_eq!(kept_state(&h), without_stamps(before));
    // The stamp's atomic write leaves its temporary file beside it until the rename.
    let kept = kept_state(&h);
    fs::write(
        std::path::Path::new(&stamp).with_file_name(".brain-inflight"),
        "x",
    )
    .unwrap();
    assert_eq!(kept_state(&h), kept);
}

#[test]
fn a_peek_changes_nothing_a_reader_keeps() {
    let h = home();
    post(&h, "writer", "For reader: one");
    for _ in 0..2 {
        let got = once(&h, &["--as", "reader", "--peek"]);
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(got[0].contains(">For reader: one</post>"), "{got:?}");
    }
    assert_eq!(reader_state(&h), []);
    assert_eq!(asks_shown(&h), 0);
    let got = once(&h, &["--as", "reader"]);
    assert!(got[0].contains(">For reader: one</post>"), "{got:?}");
}

#[test]
fn a_peek_takes_no_watch_from_another() {
    let h = home();
    post(&h, "writer", "one");
    let mut owner = Watch::start(&h, &["--as", "reader", "--named"], &[]);
    let held = kept_state(&h);
    let got = once(&h, &["--as", "reader", "--peek"]);
    assert!(got[0].contains(">one</post>"), "{got:?}");
    assert_eq!(kept_state(&h), held);
    post(&h, "writer", "reader, two");
    let line = owner.next(BOUND).expect("the watch gave way to a peek");
    assert!(line.contains(">reader, two</post>"), "{line}");
    assert_eq!(owner.exits_within(Duration::from_secs(1)), None);
}

#[test]
fn a_running_peek_gives_each_post_once() {
    let h = home();
    post(&h, "writer", "one");
    post(&h, "writer", "[Keepalive] alive");
    let w = Watch::start(
        &h,
        &["--as", "reader", "--peek", "--ignore", "[keepalive]"],
        &[("BRAIN_TEST_REREAD_MS", "200")],
    );
    assert!(w.next(BOUND).unwrap().contains(">one</post>"));
    assert_eq!(w.next(Duration::from_secs(1)), None, "given twice");
    post(&h, "writer", "two");
    assert!(w.next(BOUND).unwrap().contains(">two</post>"));
    assert_eq!(w.next(Duration::from_secs(1)), None);
    assert_eq!(reader_state(&h), []);
}

#[test]
fn a_running_peek_goes_past_a_full_page() {
    let h = home();
    for i in 0..60 {
        post(&h, "writer", &format!("note {i}"));
    }
    let got = once(&h, &["--as", "reader", "--peek"]);
    assert_eq!(got.len(), 60);
    assert!(got[59].contains(">note 59</post>"), "{}", got[59]);
}

#[test]
fn a_watch_of_several_rooms_hears_each_and_no_other() {
    let h = home();
    let w = Watch::start(
        &h,
        &["--as", "reader", "--room", "alpha", "--room", "beta"],
        &[],
    );
    post_in(&h, "alpha", "in alpha");
    assert!(w.next(BOUND).unwrap().contains(">in alpha</post>"));
    post_in(&h, "gamma", "in gamma");
    post_in(&h, "beta", "in beta");
    assert!(w.next(BOUND).unwrap().contains(">in beta</post>"));
    assert_eq!(w.next(Duration::from_secs(1)), None);
    drop(w);
    let left = h.run(&["room", "new", "--room", "gamma", "--as", "reader"]);
    assert!(left.contains("in gamma"), "{left}");
}

#[test]
fn a_watch_refused_for_one_room_takes_no_other() {
    let h = home();
    for args in [
        &["--room", "alpha", "--room", "../x"][..],
        &["--ignore", ""][..],
    ] {
        let mut w = h.command();
        let out = w
            .args(["room", "watch", "--as", "reader"])
            .args(args)
            .output()
            .unwrap();
        assert!(!out.status.success(), "{args:?} {out:?}");
        assert_eq!(reader_state(&h), [], "{args:?}");
    }
}

#[test]
fn an_ignored_post_is_not_given_and_counts_as_seen() {
    let h = home();
    post(&h, "writer", "For reader: [Keepalive] alive");
    h.run(&[
        "--now",
        T,
        "room",
        "post",
        "ping",
        "--title",
        "[KEEPALIVE] ping",
        "--as",
        "writer",
    ]);
    post(&h, "writer", "real work");
    let got = once(&h, &["--as", "reader", "--ignore", "[keepalive]"]);
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(got[0].contains(">real work</post>"), "{got:?}");
    assert_eq!(asks_shown(&h), 0, "an ask never given was not shown");
    assert_eq!(new_titles(&h, "reader").trim(), "nothing new in squads");
}

#[test]
fn a_watch_given_kinds_passes_over_the_rest_and_a_missing_or_unknown_kind_is_an_ask() {
    let h = home();
    for (kind, text) in [
        ("status", "routine"),
        ("red", "broken"),
        ("person", "for them"),
    ] {
        h.run(&[
            "--now", T, "room", "post", text, "--as", "writer", "--kind", kind,
        ]);
    }
    post(&h, "writer", "no kind");
    put(
        &h,
        "20261126T080001Z-odd.md",
        b"---\nid: a\nroom: squads\nauthor: w\nposted: 2026-11-26T08:00:01Z\ntitle: Odd\npost_kind: urgent\n---\nodd kind\n",
    );
    let got = once(&h, &["--as", "reader", "--kind", "ask", "--kind", "red"]);
    let text = got.join("\n");
    for given in ["broken", "no kind", "odd kind"] {
        assert!(text.contains(&format!(">{given}</post>")), "{got:?}");
    }
    for passed in ["routine", "for them"] {
        assert!(!text.contains(passed), "{got:?}");
    }
    assert_eq!(new_titles(&h, "reader").trim(), "nothing new in squads");
}

/// A post made now, so a batch counts its window from this moment.
fn post_now(h: &Home, room: &str, text: &str, kind: &str) {
    h.run(&[
        "room", "post", text, "--room", room, "--as", "writer", "--kind", kind,
    ]);
}

fn now_name(back: i64, slug: &str) -> String {
    let at = SystemClock.now() - jiff::SignedDuration::from_secs(back);
    format!("{}-{slug}.md", at.strftime("%Y%m%dT%H%M%SZ"))
}

/// Long enough for a watch that was going to print to have done it.
const QUIET: Duration = Duration::from_secs(4);
const BATCHED: &[&str] = &["--as", "reader", "--batch", "600"];

fn gets(w: &Watch, texts: &[&str]) {
    let got: Vec<String> = texts
        .iter()
        .map(|_| w.next(BOUND).expect("a post never arrived"))
        .collect();
    for text in texts {
        let want = format!(">{text}</post>");
        assert!(got.iter().any(|l| l.contains(&want)), "{text}: {got:?}");
    }
}

#[test]
fn without_batch_every_post_prints_at_once() {
    let h = home();
    let w = Watch::start(&h, &["--as", "reader"], &[]);
    post_now(&h, "squads", "routine", "status");
    gets(&w, &["routine"]);
}

#[test]
fn a_gated_post_stays_unseen_and_prints_with_the_next_batch() {
    let h = home();
    let w = Watch::start(&h, BATCHED, &[]);
    post_now(&h, "squads", "For reader: held", "status");
    assert_eq!(w.next(QUIET), None);
    assert_eq!(asks_shown(&h), 0);
    let peeked = once(&h, &["--as", "reader", "--peek"]);
    assert!(peeked[0].contains(">For reader: held</post>"), "{peeked:?}");
    post_now(&h, "squads", "alarm", "red");
    gets(&w, &["For reader: held", "alarm"]);
}

#[test]
fn the_window_batches_two_posts_into_one_wake() {
    let h = home();
    let mut w = Watch::start(
        &h,
        &["--as", "reader", "--once", "--batch", "15"],
        &[("BRAIN_TEST_REREAD_MS", "600000")],
    );
    post_now(&h, "squads", "one", "ask");
    std::thread::sleep(Duration::from_secs(1));
    post_now(&h, "squads", "two", "ask");
    assert_eq!(w.next(QUIET), None);
    gets(&w, &["one", "two"]);
    assert!(w.exits_within(BOUND).expect("--once stayed").success());
}

#[test]
fn a_red_post_goes_through_at_once() {
    let h = home();
    let w = Watch::start(&h, BATCHED, &[]);
    post_now(&h, "squads", "alarm", "red");
    gets(&w, &["alarm"]);
}

#[test]
fn red_from_holds_a_red_post_from_a_sender_it_does_not_name() {
    let h = home();
    let w = Watch::start(&h, &[BATCHED, &["--red-from", "chief"]].concat(), &[]);
    post_now(&h, "squads", "theirs", "red");
    assert_eq!(w.next(QUIET), None);
    h.run(&["room", "post", "chiefs", "--as", "chief", "--kind", "red"]);
    gets(&w, &["theirs", "chiefs"]);
}

#[test]
fn a_for_line_naming_nobody_still_wakes_a_batched_watch() {
    let h = home();
    let w = Watch::start(&h, &["--as", "reader", "--batch", "1", "--once"], &[]);
    post_now(&h, "squads", "For now, hold all merges", "ask");
    gets(&w, &["For now, hold all merges"]);
}

#[test]
fn a_restarted_watch_counts_the_window_from_the_post() {
    let h = home();
    put(&h, &now_name(3600, "old"), b"an hour old\n");
    let w = Watch::start(&h, BATCHED, &[]);
    let line = w.next(BOUND).expect("the old post was held again");
    assert!(line.contains("an hour old"), "{line}");
}

#[test]
fn a_half_written_post_is_not_due_until_it_settles() {
    let h = home();
    post_now(&h, "squads", "held", "status");
    let w = Watch::start(&h, BATCHED, &[]);
    put(&h, &now_name(0, "half"), &[0xff, 0xfe]);
    assert_eq!(w.next(Duration::from_secs(1)), None);
    let got = [w.next(BOUND).unwrap(), w.next(BOUND).unwrap()];
    assert!(got.iter().any(|l| l.contains(">held</post>")), "{got:?}");
    assert!(got.iter().any(|l| l.contains("unreadable=")), "{got:?}");
}

#[test]
fn a_batched_watch_that_lost_its_mark_prints_nothing() {
    let h = home();
    let mut a = Watch::start(&h, BATCHED, &[]);
    let b = Watch::start(&h, &["--as", "reader"], &[]);
    post_now(&h, "squads", "alarm", "red");
    gets(&b, &["alarm"]);
    assert!(a.exits_within(BOUND).expect("it stayed").success());
    assert_eq!(a.next(Duration::from_millis(100)), None);
}

#[test]
fn a_due_post_behind_a_full_page_of_held_ones_wakes() {
    for args in [&["--peek"][..], &[]] {
        let h = home();
        for i in 0..51 {
            post_now(&h, "squads", &format!("routine {i}"), "status");
        }
        let w = Watch::start(&h, &[BATCHED, args].concat(), &[]);
        assert_eq!(w.next(QUIET), None);
        // A later second, so it sorts after them all.
        std::thread::sleep(Duration::from_millis(1100));
        post_now(&h, "squads", "alarm", "red");
        let got: Vec<String> = (0..52).map(|_| w.next(BOUND).expect("held")).collect();
        assert!(got[51].contains(">alarm</post>"), "{args:?}: {}", got[51]);
    }
}

#[test]
fn a_post_a_batched_watch_passes_over_wakes_nothing() {
    let h = home();
    let w = Watch::start(&h, &[BATCHED, &["--ignore", "keepalive"]].concat(), &[]);
    post_now(&h, "squads", "held", "status");
    post_now(&h, "squads", "keepalive", "red");
    h.run(&["room", "post", "mine", "--as", "reader", "--kind", "red"]);
    assert_eq!(w.next(QUIET), None);
}

#[test]
fn a_post_a_named_batched_watch_would_not_print_wakes_nothing() {
    let h = home();
    let w = Watch::start(&h, &[BATCHED, &["--named"]].concat(), &[]);
    post_now(&h, "squads", "For reader: held", "status");
    post_now(&h, "squads", "alarm for another", "red");
    put(&h, &now_name(3600, "empty"), b"");
    assert_eq!(w.next(QUIET), None);
}

#[test]
fn a_post_a_batched_peek_has_given_wakes_nothing_again() {
    let h = home();
    let w = Watch::start(&h, &[BATCHED, &["--peek"]].concat(), &[]);
    post_now(&h, "squads", "alarm", "red");
    gets(&w, &["alarm"]);
    post_now(&h, "squads", "held", "status");
    assert_eq!(w.next(QUIET), None);
}

#[test]
fn a_due_post_in_one_room_prints_the_held_ones_of_another() {
    let h = home();
    post_now(&h, "other", "held", "status");
    let w = Watch::start(
        &h,
        &[BATCHED, &["--room", "squads", "--room", "other"]].concat(),
        &[],
    );
    assert_eq!(w.next(QUIET), None);
    post_now(&h, "squads", "alarm", "red");
    gets(&w, &["held", "alarm"]);
}

#[test]
fn a_post_with_no_frontmatter_is_batched() {
    let h = home();
    let w = Watch::start(&h, BATCHED, &[]);
    put(&h, &now_name(0, "hand"), b"by hand\n");
    assert_eq!(w.next(QUIET), None);
    post_now(&h, "squads", "alarm", "red");
    let got = [w.next(BOUND).unwrap(), w.next(BOUND).unwrap()];
    assert!(got.iter().any(|l| l.contains("by hand")), "{got:?}");
}

#[test]
fn red_from_refuses_a_name_that_reads_as_none() {
    let h = home();
    for name in ["", "the ", "[abc]"] {
        let out = h
            .command()
            .args(["room", "watch", "--batch", "5", "--red-from", name])
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{name:?}: {said}");
        assert!(said.contains("names nobody"), "{name:?}: {said}");
    }
    for args in [
        &["--red-from", "chief"][..],
        &["--batch", "0"],
        &["--batch", "3601"],
    ] {
        let out = h
            .command()
            .args(["room", "watch"])
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}: {out:?}");
    }
}
