//! `brain work ring` and its answer. Every name here is made up.

use std::fs;
use std::process::Output;

use brain_index::files;

use super::Home;
use super::daemon::{Daemon, until};
use super::mcp::Mcp;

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

fn owner(h: &Home) -> String {
    let config = fs::read_to_string(h.home.path().join("config/config.toml")).unwrap();
    let me = config
        .lines()
        .find_map(|l| l.strip_prefix("me = "))
        .unwrap();
    me.trim_matches('"').to_string()
}

/// The id in "Rang noor": <id>, posted in rings.".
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
fn another_question_wait_or_person_is_another_ring() {
    let h = home();
    let mut ids = vec![rung(&said(&h, "s1", NOW, &ASK))];
    for (at, other) in [(4, "which date?"), (6, "the poster")] {
        let mut ask = ASK;
        ask[at] = other;
        ids.push(rung(&said(&h, "s1", NEXT, &ask)));
    }
    let mut ask = ASK;
    ask[2] = "ana";
    let reply = said(&h, "s1", NEXT, &ask);
    assert!(reply.starts_with("Rang ana: "), "{reply}");
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 3);
    assert_eq!(posts(&h, "rings").len(), 4);
}

#[test]
fn an_asker_no_post_could_have_leaves_nothing_behind() {
    let h = home();
    let owner = owner(&h);
    for (name, why) in [(owner.as_str(), "cannot post as"), ("  ", "not blank")] {
        let said = refused(&h, NOW, &[&ASK[..], &["--as", name]].concat());
        assert!(said.contains(why), "{said}");
    }
    assert!(said(&h, "s1", NOW, &["open", "--all"]).starts_with("0 open"));
    assert!(posts(&h, "rings").is_empty());
}

#[test]
fn a_question_the_room_would_refuse_leaves_no_ring() {
    let h = home();
    let list = h.home.path().join("names.txt");
    fs::write(&list, "Ysolde\n").unwrap();
    let guard = format!(
        "guarded = [\"rings\"]\nnames_lists = ['{}']\n",
        list.display()
    );
    fs::write(h.home.path().join("config/rooms-guard.toml"), guard).unwrap();
    let mut ask = ASK;
    ask[4] = "which proof for Ysolde?";
    refused(&h, NOW, &ask);
    assert!(said(&h, "s1", NOW, &["open", "--all"]).starts_with("0 open"));
}

#[test]
fn a_new_owner_does_not_change_who_is_asked() {
    let h = home();
    let id = rung(&said(&h, "s1", NOW, &ASK));
    said(
        &h,
        "s1",
        NOW,
        &["start", &id, "--version", "1", "--owner", "bo"],
    );
    let other = refused(&h, NEXT, &["answer", &id, "blue", "--as", "bo"]);
    assert!(other.contains("only noor answers"), "{other}");
    let again = said(&h, "s1", NEXT, &ASK);
    assert!(
        again.starts_with(&format!("Already open: {id}.")),
        "{again}"
    );
    said(&h, "s3", NEXT, &["answer", &id, "blue", "--as", "noor"]);
}

#[test]
fn a_ring_whose_wait_moved_to_another_room_is_not_open() {
    let h = home();
    let id = rung(&said(&h, "s1", NOW, &ASK));
    said(&h, "s1", NOW, &["release", &id, "--version", "1"]);
    said(
        &h,
        "s1",
        NOW,
        &["lock", &id, "--version", "2", "--waits-for", "noor"],
    );
    let elsewhere = [
        "await",
        &id,
        "--version",
        "3",
        "--room",
        "other",
        "--author",
        "noor",
    ];
    said(&h, "s1", NOW, &elsewhere);
    let gone = refused(&h, NEXT, &["answer", &id, "late", "--as", "noor"]);
    assert!(gone.contains("no longer open"), "{gone}");
    assert_ne!(rung(&said(&h, "s1", NEXT, &ASK)), id);
}

#[test]
fn the_ring_tool_rings_and_answers_under_the_servers_name() {
    let h = home();
    let id = rung(&said(&h, "s1", NOW, &ASK));
    let mut person = Mcp::spawn(&h, &[], &["--as", "noor", "--now", NEXT]);
    let answer = serde_json::json!({"action": "answer", "node": id, "text": "blue"});
    let (reply, err) = person.text("ring", answer);
    assert!(!err, "{reply}");
    assert!(reply.starts_with(&format!("Answered {id}")), "{reply}");

    let ask = serde_json::json!({
        "action": "ring", "person": "noor", "question": "which date?", "waits": "the menu",
    });
    let (reply, err) = Mcp::start_as(&h, "ana").text("ring", ask);
    assert!(!err, "{reply}");
    assert!(posts(&h, "rings").iter().any(|p| p.contains("author: ana")));
}

#[test]
fn the_ring_tool_never_acts_as_the_owner() {
    let h = home();
    let me = owner(&h);
    let mut ask = ASK;
    ask[2] = &me;
    let reply = said(&h, "s1", NOW, &ask);
    let id = reply.split([' ', ',']).find(|w| w.len() == 36).unwrap();
    let id = id.trim_end_matches('.');
    let mut tool = Mcp::start(&h);
    let answer = serde_json::json!({"action": "answer", "node": id, "text": "blue", "as": me});
    let (reply, err) = tool.text("ring", answer);
    assert!(err && reply.contains("never acts as"), "{reply}");
    assert!(reply.contains("answers from a terminal"), "{reply}");

    let ask = serde_json::json!({
        "action": "ring", "person": "noor", "question": "q", "waits": "the menu", "as": me,
    });
    let (reply, err) = tool.text("ring", ask);
    assert!(err && reply.contains("never acts as"), "{reply}");

    let ask = serde_json::json!({
        "action": "ring", "person": "noor", "question": "q", "waits": "the menu",
    });
    let (reply, err) = Mcp::start_as(&h, &me).text("ring", ask);
    assert!(err && reply.contains("never acts as"), "{reply}");
    assert_eq!(posts(&h, "rings").len(), 1);
}

#[test]
fn a_question_with_nothing_to_read_rings_nobody() {
    let h = home();
    let mut ask = ASK;
    ask[4] = "?";
    refused(&h, NOW, &ask);
    assert!(said(&h, "s1", NOW, &["open", "--all"]).starts_with("0 open"));
}

#[test]
fn a_ring_whose_mark_fails_still_gives_its_id() {
    let h = home();
    said(&h, "s1", NOW, &["open", "--all"]);
    rusqlite::Connection::open(h.home.path().join("data").join(files::BRAIN))
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER no_mark BEFORE UPDATE OF adapter_kind ON work_nodes
             BEGIN SELECT RAISE(ABORT, 'no mark'); END",
        )
        .unwrap();
    let out = run(&h, "s1", NOW, &ASK);
    assert!(out.status.success(), "{out:?}");
    rung(&String::from_utf8(out.stdout).unwrap());
    let log = String::from_utf8(out.stderr).unwrap();
    assert!(log.contains("posted but not marked"), "{log}");
}

#[test]
fn a_name_over_two_lines_rings_nobody() {
    let h = home();
    let mut ask = ASK;
    ask[2] = "noor\nbo";
    let why = refused(&h, NOW, &ask);
    assert!(why.contains("on one line"), "{why}");
    assert!(said(&h, "s1", NOW, &["open", "--all"]).starts_with("0 open"));
    assert!(posts(&h, "rings").is_empty());
}

#[test]
fn a_reply_says_who_will_not_hear_of_it() {
    let h = home();
    let mut ask = ASK;
    ask[2] = "Dr. Noor";
    let reply = said(&h, "s1", NOW, &ask);
    assert!(reply.contains("Reached nobody: dr."), "{reply}");
    assert!(reply.contains("will be in rings only"), "{reply}");
    let id = rung(&said(&h, "s1", NOW, &ASK));
    let answer = said(&h, "s3", NEXT, &["answer", &id, "blue", "--as", "noor"]);
    assert!(answer.contains("until brain's daemon runs"), "{answer}");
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
    let me = owner(&h);
    let mut ask = ASK;
    ask[2] = &me;
    let reply = said(&h, "s1", NOW, &ask);
    assert!(reply.contains("nobody was told"), "{reply}");
    let post = &posts(&h, "rings")[0];
    assert!(post.contains("To answer from a terminal:"), "{post}");
    assert!(!post.contains("ring tool"), "{post}");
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
