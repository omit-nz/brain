//! A blocked node's owner is told, by one room post, what became of its blocker. The daemon looks
//! every 100 ms here, and every absence waits for a witness first. Every name here is made up.

use std::fs;

use super::Home;
use super::daemon::{Daemon, until};
use super::work_cmd::{change, db, held, home, waiting_on_decision, work};

/// A little after the commands' own time, and a day after the date a step has.
const DAEMON: &str = "2026-11-26T08:01:00Z";
const PAST_DATE: &str = "2026-12-01T08:00:00Z";
const EVERY: (&str, &str) = ("BRAIN_TEST_SCHEDULED_EVERY_MS", "100");
/// It looks once at its start and then not again within a test.
const RARELY: (&str, &str) = ("BRAIN_TEST_SCHEDULED_EVERY_MS", "600000");

/// The posts of the review room that hold `words`.
fn posts(h: &Home, words: &str) -> Vec<String> {
    let dir = h.vault.path().join("rooms/review");
    if !dir.is_dir() {
        return Vec::new();
    }
    fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap())
        // Not a writer's temporary file, which starts with a dot and can go meanwhile.
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| fs::read_to_string(e.path()).unwrap())
        .filter(|t| t.contains(words))
        .collect()
}

fn freed(step: &str, by: &str) -> String {
    format!("For sam: work:{step} is free because work:{by} is done.")
}

fn dropped(step: &str, by: &str) -> String {
    format!(
        "For sam: work:{step} is still blocked on work:{by}, which was dropped, so no answer is coming."
    )
}

fn late(step: &str, by: &str) -> String {
    format!("For sam: work:{step} is still blocked on work:{by}, which has passed its date.")
}

fn wait_post(h: &Home, d: &Daemon, words: &str) {
    until(words, || !posts(h, words).is_empty(), || d.stderr());
}

/// The wakes said to be posted, and those still owed.
fn wakes(h: &Home) -> (i64, i64) {
    let sql = "SELECT count(posted_at), count(*) - count(posted_at) FROM work_wakes";
    db(h)
        .query_row(sql, [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
}

/// Two steps freed and told in turn, so a look that began after this call is over.
fn witness(h: &Home, d: &Daemon) {
    for _ in 0..2 {
        let (step, decision) = waiting_on_decision(h, "noor");
        change(h, "done", &decision, &[]);
        wait_post(h, d, &freed(&step, &decision));
    }
}

#[test]
fn a_done_blocker_tells_the_owner_once_and_names_only_ids() {
    let h = home();
    let (step, decision) = waiting_on_decision(&h, "noor");
    assert_eq!(held(&h), 1);
    let d = Daemon::start_at(&h, DAEMON, &[EVERY]);
    change(&h, "done", &decision, &[]);
    let words = freed(&step, &decision);
    wait_post(&h, &d, &words);
    witness(&h, &d);
    let told = posts(&h, &words);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(
        told[0].contains("author: brain work (scheduled)"),
        "{told:?}"
    );
    for secret in ["which paper", "print the menu", "the bakery menu"] {
        assert!(!told[0].contains(secret), "{told:?}");
    }
    assert_eq!(held(&h), 0);
}

#[test]
fn a_blocker_closed_by_an_answer_tells_the_owner_once() {
    let h = home();
    let (step, decision) = waiting_on_decision(&h, "noor");
    change(
        &h,
        "await",
        &decision,
        &["--room", "answers", "--author", "noor"],
    );
    let answer = format!("answered work:{decision}");
    h.run(&[
        "--now",
        "2026-11-26T08:00:30Z",
        "room",
        "post",
        "--room",
        "answers",
        "--as",
        "noor",
        &answer,
    ]);
    let d = Daemon::start_at(&h, DAEMON, &[EVERY]);
    let words = freed(&step, &decision);
    wait_post(&h, &d, &words);
    witness(&h, &d);
    assert_eq!(posts(&h, &words).len(), 1);
}

#[test]
fn a_wake_owed_when_the_daemon_dies_is_posted_once_by_the_next() {
    let h = home();
    let mut d = Daemon::start_at(&h, DAEMON, &[RARELY]);
    // Its one look is over: this was owed before it, and is told.
    d.wait_for_passes(1);
    let (step, decision) = waiting_on_decision(&h, "noor");
    change(&h, "done", &decision, &[]);
    assert_eq!(wakes(&h), (0, 1));
    d.kill();
    let words = freed(&step, &decision);
    assert_eq!(posts(&h, &words), Vec::<String>::new());
    let d = Daemon::start_at(&h, DAEMON, &[EVERY]);
    wait_post(&h, &d, &words);
    witness(&h, &d);
    assert_eq!(posts(&h, &words).len(), 1);
}

#[test]
fn a_daemon_that_dies_after_the_post_and_before_its_record_posts_no_second() {
    let h = home();
    let (step, decision) = waiting_on_decision(&h, "noor");
    change(&h, "done", &decision, &[]);
    let words = freed(&step, &decision);
    let gap = ("BRAIN_TEST_HELD_REMOVE_MS", "600000");
    let mut d = Daemon::start_at(&h, DAEMON, &[EVERY, gap]);
    wait_post(&h, &d, &words);
    d.kill();
    assert_eq!(wakes(&h), (0, 1));
    let d = Daemon::start_at(&h, DAEMON, &[EVERY]);
    until("the wake recorded", || wakes(&h) == (1, 0), || d.stderr());
    witness(&h, &d);
    assert_eq!(posts(&h, &words).len(), 1);
}

#[test]
fn a_dropped_blocker_tells_the_owner_no_answer_is_coming() {
    let h = home();
    let (step, decision) = waiting_on_decision(&h, "noor");
    change(&h, "drop", &decision, &[]);
    let d = Daemon::start_at(&h, DAEMON, &[EVERY]);
    let words = dropped(&step, &decision);
    wait_post(&h, &d, &words);
    witness(&h, &d);
    assert_eq!(posts(&h, &words).len(), 1);
    assert!(work(&h, &["show", &step]).contains("blocked"));
}

#[test]
fn a_blocker_past_its_date_tells_the_owner_once() {
    let h = home();
    let (step, decision) = waiting_on_decision(&h, "noor");
    let words = late(&step, &decision);
    {
        let d = Daemon::start_at(&h, DAEMON, &[EVERY]);
        witness(&h, &d);
        assert_eq!(posts(&h, &words), Vec::<String>::new());
    }
    for _ in 0..2 {
        let d = Daemon::start_at(&h, PAST_DATE, &[EVERY]);
        wait_post(&h, &d, &words);
        witness(&h, &d);
    }
    assert_eq!(posts(&h, &words).len(), 1);
}

#[test]
fn an_undone_done_tells_nobody() {
    let h = home();
    let (step, decision) = waiting_on_decision(&h, "noor");
    let done = change(&h, "done", &decision, &[]);
    assert_eq!(wakes(&h), (0, 1));
    work(&h, &["undo", &done.batch]);
    assert_eq!(wakes(&h), (0, 0));
    let d = Daemon::start_at(&h, DAEMON, &[EVERY]);
    witness(&h, &d);
    assert_eq!(posts(&h, &freed(&step, &decision)), Vec::<String>::new());
}

#[test]
fn a_room_that_cannot_be_written_is_said_once_and_tried_again() {
    let h = home();
    let (step, decision) = waiting_on_decision(&h, "noor");
    let words = freed(&step, &decision);
    h.put("rooms/review", "a file, not a room\n");
    change(&h, "done", &decision, &[]);
    let d = Daemon::start_at(&h, DAEMON, &[EVERY]);
    let said = || {
        let log = d.stderr();
        log.lines().filter(|l| l.starts_with("wakes: ")).count()
    };
    until("the room said", || said() > 0, || d.stderr());
    // Two answers closed in turn: a look that began after the first line is over.
    for _ in 0..2 {
        let node = super::work_cmd::step(&h, "choose the flour", "noor");
        change(
            &h,
            "await",
            &node,
            &["--room", "answers", "--author", "noor"],
        );
        let answer = format!("answered work:{node}");
        let at = "2026-11-26T08:00:30Z";
        h.run(&[
            "--now", at, "room", "post", "--room", "answers", "--as", "noor", &answer,
        ]);
        let done = || work(&h, &["show", &node]).contains("  done  ");
        until("the answer taken", done, || d.stderr());
    }
    assert_eq!(said(), 1, "{}", d.stderr());
    assert_eq!(wakes(&h), (0, 1));
    fs::remove_file(h.vault.path().join("rooms/review")).unwrap();
    wait_post(&h, &d, &words);
    witness(&h, &d);
    assert_eq!(posts(&h, &words).len(), 1);
}

/// The vault's own id, as its mark holds it.
pub(super) fn vault_id(h: &Home) -> String {
    let mark = fs::read_to_string(h.vault.path().join(".brain")).unwrap();
    mark.split('"').nth(1).unwrap().to_string()
}

const ELSEWHERE: &str = "0194f000-0000-7000-8000-0000000000aa";

#[test]
fn a_wake_is_owed_in_the_vault_it_was_blocked_in_and_waits_for_it() {
    let h = home();
    let (step, decision) = waiting_on_decision(&h, "noor");
    change(&h, "done", &decision, &[]);
    let owed_in = || -> String {
        let sql = "SELECT vault FROM work_wakes WHERE node = ?1";
        db(&h).query_row(sql, [&step], |r| r.get(0)).unwrap()
    };
    assert_eq!(owed_in(), vault_id(&h));
    let set = |vault: &str| {
        let sql = "UPDATE work_wakes SET vault = ?1 WHERE node = ?2";
        db(&h).execute(sql, [vault, &step]).unwrap();
    };
    set(ELSEWHERE);
    let d = Daemon::start_at(&h, DAEMON, &[EVERY]);
    let words = freed(&step, &decision);
    let waits = format!("it waits for vault {ELSEWHERE}");
    until(
        "the wait said",
        || d.stderr().contains(&waits),
        || d.stderr(),
    );
    witness(&h, &d);
    assert_eq!(posts(&h, &words), Vec::<String>::new());
    set(&vault_id(&h));
    wait_post(&h, &d, &words);
}

#[test]
fn a_wake_with_no_room_is_said_once_by_its_node_and_not_tried() {
    let h = home();
    let (step, decision) = waiting_on_decision(&h, "noor");
    // As a node blocked by a release that kept no room.
    let sql = "UPDATE work_nodes SET follow_up_room = '' WHERE id = ?1";
    db(&h).execute(sql, [&step]).unwrap();
    change(&h, "done", &decision, &[]);
    let d = Daemon::start_at(&h, DAEMON, &[EVERY]);
    let said = || -> Vec<String> {
        let log = d.stderr();
        log.lines()
            .filter(|l| l.starts_with("wakes: "))
            .map(str::to_string)
            .collect()
    };
    until("the wake said", || !said().is_empty(), || d.stderr());
    witness(&h, &d);
    let said = said();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains(&step), "{said:?}");
    assert!(!said[0].contains("tried again"), "{said:?}");
}
