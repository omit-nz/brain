//! A blocked node's owner is told, by one room post, what became of its blocker. The daemon looks
//! every 100 ms here, and every absence waits for a witness first. Every name here is made up.

use std::fs;

use super::Home;
use super::daemon::{Daemon, until};
use super::work_cmd::{change, db, held, home, vault_id, waiting_on_decision, work};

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
        "For sam: work:{step} is still blocked on work:{by}, which was dropped, so no answer is \
         coming."
    )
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

/// What brain 0.14 told of a date that passed is kept as it was, for the release that tells of one
/// again.
#[test]
fn a_passed_date_and_a_late_wake_of_0_14_post_nothing_and_the_row_stays() {
    let h = home();
    let (step, decision) = waiting_on_decision(&h, "noor");
    let sql = "INSERT INTO work_wakes(id, node, blocker, kind, room, vault, at, passed)
               SELECT '0194f000-0000-7000-8000-00000000000b', ?1, id, 'late', 'review', ?3,
                      target_date, target_date
                 FROM work_nodes WHERE id = ?2";
    let carried = [&step, &decision, &vault_id(&h)];
    assert_eq!(db(&h).execute(sql, carried).unwrap(), 1);
    let d = Daemon::start_at(&h, PAST_DATE, &[EVERY]);
    witness(&h, &d);
    assert_eq!(posts(&h, "passed its date"), Vec::<String>::new());
    let late = "SELECT count(*), count(posted_at) FROM work_wakes WHERE kind = 'late'";
    let kept: (i64, i64) = (db(&h).query_row(late, [], |r| Ok((r.get(0)?, r.get(1)?)))).unwrap();
    assert_eq!(kept, (1, 0), "{}", d.stderr());
}

/// Its post is gone from the room, so only the record can say it was made.
#[test]
fn a_wake_0_14_posted_is_not_posted_again() {
    let h = home();
    let (freed_step, done) = waiting_on_decision(&h, "noor");
    change(&h, "done", &done, &[]);
    let (waiting, given_up) = waiting_on_decision(&h, "noor");
    change(&h, "drop", &given_up, &[]);
    let conn = db(&h);
    conn.execute_batch(
        "INSERT INTO work_wakes(id, node, blocker, kind, room, vault, at, batch)
         SELECT '0194f000-0000-7000-8000-00000000000c', n.node, m.node, 'done', 'review', '',
                n.at, n.batch
           FROM work_moves n JOIN work_moves m ON m.batch = n.batch AND m.to_state = 'done'
          WHERE n.from_state = 'blocked' AND NOT EXISTS (SELECT 1 FROM work_wakes);
         INSERT INTO work_wakes(id, node, blocker, kind, room, vault, at, passed)
         SELECT '0194f000-0000-7000-8000-00000000000d', n.id, m.node, 'dropped', 'review', '',
                m.at, m.at
           FROM work_moves m JOIN work_nodes n ON n.blocker_ref = m.node
          WHERE m.to_state = 'dropped';
         UPDATE work_wakes SET posted_at = at;",
    )
    .unwrap();
    assert_eq!(wakes(&h), (2, 0));
    let d = Daemon::start_at(&h, DAEMON, &[EVERY]);
    witness(&h, &d);
    for words in [freed(&freed_step, &done), dropped(&waiting, &given_up)] {
        assert_eq!(posts(&h, &words), Vec::<String>::new());
    }
}

/// It asks nothing, so sam owes it no answer. What bo asks in the same room is the control.
#[test]
fn a_wake_that_was_shown_raises_no_unanswered_slip() {
    let h = home();
    let at = |now: &str, args: &[&str]| h.run(&[&["--now", now], args].concat());
    let config = h.home.path().join("config/config.toml");
    let was = fs::read_to_string(&config).unwrap();
    fs::write(
        &config,
        format!("{was}\n[rooms]\nunread_asks = \"slips\"\n"),
    )
    .unwrap();
    at("2026-11-26T07:00:00Z", &["unread-asks", "tick"]);
    let (step, decision) = waiting_on_decision(&h, "noor");
    change(&h, "done", &decision, &[]);
    let words = freed(&step, &decision);
    {
        let d = Daemon::start_at(&h, DAEMON, &[EVERY]);
        wait_post(&h, &d, &words);
        until("the wake recorded", || wakes(&h) == (1, 0), || d.stderr());
    }
    let room = ["--room", "review", "--as"];
    let ask = [
        &["room", "post"],
        &room[..],
        &["bo", "For sam: which oven?"],
    ]
    .concat();
    at(DAEMON, &ask);
    let shown = at(
        "2026-11-26T08:10:00Z",
        &[&["room", "new"], &room[..], &["sam"]].concat(),
    );
    assert!(shown.contains(&words), "{shown}");
    at("2026-11-26T21:00:00Z", &["unread-asks", "tick"]);
    let listed = h.run(&["unread-asks"]);
    let raised = listed.matches("unanswered (shadow, not posted)").count();
    assert_eq!(raised, 1, "{listed}");
}

/// The graph is a table any writer of it can fill, so the room it names may be none.
#[test]
fn a_wake_in_a_room_that_is_no_room_name_is_said_and_not_posted() {
    let h = home();
    let (_, decision) = waiting_on_decision(&h, "noor");
    change(&h, "done", &decision, &[]);
    db(&h)
        .execute("UPDATE work_wakes SET room = '../inbox'", [])
        .unwrap();
    let d = Daemon::start_at(&h, DAEMON, &[EVERY]);
    let said = || d.stderr().lines().any(|l| l.starts_with("wakes: "));
    until("the room refused", said, || d.stderr());
    assert!(!h.vault.path().join("inbox").exists(), "{}", d.stderr());
    assert_eq!(wakes(&h), (0, 1));
}
