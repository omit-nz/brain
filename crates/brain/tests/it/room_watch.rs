//! `brain room watch`: a line a post as it lands, woken by the room folder's own events.

use std::fs;
use std::io::{BufRead, BufReader};
use std::process::{Child, Stdio};
use std::sync::mpsc::Receiver;
use std::time::Duration;

use super::Home;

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
        let mut first = String::new();
        err.read_line(&mut first).unwrap();
        assert!(first.starts_with("watching "), "{first:?}");
        let out = BufReader::new(child.stdout.take().unwrap());
        let (tx, lines) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for l in out.lines() {
                if tx.send(l.unwrap()).is_err() {
                    break;
                }
            }
        });
        Watch { child, lines }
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

#[test]
fn a_watch_hears_a_post_as_it_lands() {
    let h = home();
    let w = Watch::start(&h, &["--as", "reader"], &[]);
    post(&h, "writer", "hello there");
    let line = w.next(BOUND).expect("the post never arrived");
    assert!(line.contains("author=\"writer\""), "{line}");
    assert!(line.contains(">hello there</post>"), "{line}");
}

#[test]
fn a_deaf_watch_hears_nothing_until_its_reread() {
    let h = home();
    let deaf = Watch::start(&h, &["--as", "a"], &[("BRAIN_TEST_DEAF_WATCH", "1")]);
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
    let w = Watch::start(&h, &["--as", "reader"], &[]);
    post(&h, "reader", "mine");
    post(&h, "writer", "theirs");
    let line = w.next(BOUND).unwrap();
    assert!(line.contains(">theirs</post>"), "{line}");
    // The seen set is saved just after the line is written; a kill in between shows it again.
    std::thread::sleep(Duration::from_secs(1));
    drop(w);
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
    let w = Watch::start(&h, &["--as", "Ana", "--named"], &[]);
    assert!(w.next(BOUND).unwrap().contains("title=\"ask ana\""));
    assert!(w.next(BOUND).unwrap().contains("Ana, look"));
    assert_eq!(w.next(Duration::from_secs(1)), None);
    drop(w);
    let rest = new_titles(&h, "Ana");
    assert!(rest.contains("note 0"), "{rest}");
    assert!(rest.contains("10 more not shown"), "{rest}");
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
}

#[test]
fn a_closed_reader_ends_the_watch() {
    let h = home();
    let mut w = Watch::start(&h, &["--as", "reader"], &[]);
    // Dropping the receiving end lets the reading thread end, which closes the pipe.
    let Watch { lines, .. } = &mut w;
    drop(std::mem::replace(lines, std::sync::mpsc::channel().1));
    post(&h, "writer", "one");
    post(&h, "writer", "two");
    assert!(w.exits_within(BOUND).expect("it kept watching").success());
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
