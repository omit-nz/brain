//! `brain work ring` and its answer. Every name here is made up.

use std::fs;
use std::process::Output;

use brain_index::files;

use super::Home;
use super::daemon::{Daemon, until};

const NOW: &str = "2026-11-26T08:00:00Z";
const NEXT: &str = "2026-11-26T08:00:01Z";
const ASK: [&str; 7] = [
    "ring",
    "--to",
    "noor",
    "--question",
    "which proof?",
    "--waits",
    "the menu",
];

fn home() -> Home {
    let h = Home::new();
    h.init();
    h.run(&["index"]);
    h
}

fn run(h: &Home, session: &str, at: &str, args: &[&str]) -> Output {
    h.brain()
        .args(["--now", at, "work"])
        .args(args)
        .env("CLAUDE_CODE_SESSION_ID", session)
        .output()
        .unwrap()
}

fn said(h: &Home, session: &str, at: &str, args: &[&str]) -> String {
    let out = run(h, session, at, args);
    assert!(out.status.success(), "{args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap()
}

fn refused(h: &Home, at: &str, args: &[&str]) -> String {
    let out = run(h, "s1", at, args);
    assert!(!out.status.success(), "{args:?} passed: {out:?}");
    String::from_utf8(out.stderr).unwrap()
}

fn posts(h: &Home, room: &str) -> Vec<String> {
    fs::read_dir(h.vault.path().join("rooms").join(room)).map_or_else(
        |_| Vec::new(),
        |dir| {
            dir.map(|f| fs::read_to_string(f.unwrap().path()).unwrap())
                .collect()
        },
    )
}

/// The id in "Rang noor: <id>, posted in rings.".
fn rung(said: &str) -> String {
    let after = said.strip_prefix("Rang noor: ").expect(said);
    after.split(',').next().unwrap().to_string()
}

#[test]
fn the_same_ask_from_a_session_is_one_node_and_one_post() {
    let h = home();
    let id = rung(&said(&h, "s1", NOW, &ASK));
    let again = said(&h, "s1", NEXT, &ASK);
    assert!(
        again.starts_with(&format!("Already open: {id}.")),
        "{again}"
    );
    assert_eq!(posts(&h, "rings").len(), 1);
    assert!(posts(&h, "rings")[0].contains("For noor: which proof?"));

    let other = rung(&said(&h, "s2", NEXT, &ASK));
    assert_ne!(other, id);
    let named = [&ASK[..], &["--as", "ana"]].concat();
    assert_ne!(rung(&said(&h, "s1", NEXT, &named)), id);
    let open = said(&h, "s1", NEXT, &["open", "--owner", "noor"]);
    assert!(open.starts_with("3 open"), "{open}");

    let blank = ["ring", "--to", "noor", "--question", "q", "--waits", " "];
    assert!(refused(&h, NOW, &blank).contains("what waits on it"));
}

#[test]
fn only_the_person_asked_answers_and_the_daemon_closes_the_ring() {
    let h = home();
    h.run(&["room", "post", "--room", "lane-ana", "--as", "ana", "up"]);
    h.run(&["room", "new", "--room", "lane-ana", "--as", "ana"]);
    let ask = [&ASK[..], &["--as", "ana"]].concat();
    let id = rung(&said(&h, "s1", NOW, &ask));

    let other = refused(&h, NEXT, &["answer", &id, "the blue one", "--as", "ana"]);
    assert!(other.contains("only noor answers"), "{other}");
    let early = refused(&h, NOW, &["answer", &id, "the blue one", "--as", "noor"]);
    assert!(early.contains("too soon"), "{early}");
    let empty = refused(&h, NEXT, &["answer", &id, " ", "--as", "noor"]);
    assert!(empty.contains("says something"), "{empty}");
    assert_eq!(posts(&h, "rings").len(), 1);

    said(
        &h,
        "s3",
        NEXT,
        &["answer", &id, "the blue one", "--as", "noor"],
    );
    let line = format!("answered work:{id}\nthe blue one");
    assert!(posts(&h, "lane-ana").iter().any(|p| p.contains(&line)));

    let d = Daemon::start_at(
        &h,
        "2026-11-26T08:01:00Z",
        &[("BRAIN_TEST_SCHEDULED_EVERY_MS", "100")],
    );
    until(
        "the ring closed",
        || said(&h, "s1", NEXT, &["open", "--owner", "noor"]).starts_with("0 open"),
        || d.stderr(),
    );
}

#[test]
fn a_ring_that_could_not_be_posted_is_posted_by_the_same_ask() {
    let h = home();
    fs::create_dir_all(h.vault.path().join("rooms")).unwrap();
    let blocked = h.vault.path().join("rooms/rings");
    fs::write(&blocked, "").unwrap();

    let out = run(&h, "s1", NOW, &ASK);
    let reply = String::from_utf8(out.stdout).unwrap();
    let id = reply.split(' ').next().unwrap();
    assert!(reply.contains("is made but not posted"), "{reply}");
    let log = String::from_utf8(out.stderr).unwrap();
    assert!(log.contains(&format!("ring: {id} is not posted")), "{log}");

    fs::remove_file(&blocked).unwrap();
    assert_eq!(rung(&said(&h, "s1", NEXT, &ASK)), id);
    assert_eq!(posts(&h, "rings").len(), 1);

    said(&h, "s1", NEXT, &["drop", id, "--version", "1"]);
    let gone = refused(&h, NEXT, &["answer", id, "late", "--as", "noor"]);
    assert!(gone.contains("no longer open"), "{gone}");
}

#[test]
fn a_ring_for_the_owner_says_nobody_was_told() {
    let h = home();
    let config = fs::read_to_string(h.home.path().join("config/config.toml")).unwrap();
    let me = config
        .lines()
        .find_map(|l| l.strip_prefix("me = "))
        .unwrap();
    let mut ask = ASK;
    ask[2] = me.trim_matches('"');
    let reply = said(&h, "s1", NOW, &ask);
    assert!(reply.contains("nobody was told"), "{reply}");
    assert!(!said(&h, "s2", NOW, &ASK).contains("nobody was told"));
}

#[test]
fn a_quiet_person_is_still_rung_and_a_quiet_asker_answered() {
    let h = home();
    for (who, room) in [("ana", "lane-ana"), ("noor", "lane-noor")] {
        let at = "2026-11-26T05:00:00Z";
        h.run(&[
            "--now", at, "room", "post", "--room", room, "--as", who, "up",
        ]);
        h.run(&["--now", at, "room", "new", "--room", room, "--as", who]);
    }
    let ask = [&ASK[..], &["--as", "ana"]].concat();
    let reply = said(&h, "s1", NOW, &ask);
    let id = rung(&reply);
    assert!(reply.contains("noor has read nothing since"), "{reply}");
    let answer = said(&h, "s3", NEXT, &["answer", &id, "blue", "--as", "noor"]);
    assert!(answer.contains("ana has read nothing since"), "{answer}");

    let plain = ["room", "post", "--as", "ana", "For noor: still there?"];
    let out = h
        .brain()
        .args(["--now", NEXT])
        .args(plain)
        .output()
        .unwrap();
    assert!(!out.status.success(), "{out:?}");
}

#[test]
fn a_released_ring_is_not_open_and_the_same_ask_rings_again() {
    let h = home();
    let id = rung(&said(&h, "s1", NOW, &ASK));
    said(&h, "s1", NOW, &["release", &id, "--version", "1"]);
    let gone = refused(&h, NEXT, &["answer", &id, "late", "--as", "noor"]);
    assert!(gone.contains("no longer open"), "{gone}");
    assert_ne!(rung(&said(&h, "s1", NEXT, &ASK)), id);
}

#[test]
fn a_wait_with_no_words_rings_nobody() {
    let h = home();
    let mut ask = ASK;
    ask[6] = "?";
    refused(&h, NOW, &ask);
    assert!(posts(&h, "rings").is_empty());
}

#[test]
fn a_graph_that_cannot_be_opened_rings_nobody() {
    let h = home();
    fs::write(
        h.home.path().join("data").join(files::BRAIN),
        "not a database",
    )
    .unwrap();
    refused(&h, NOW, &ASK);
    assert!(posts(&h, "rings").is_empty());
}
