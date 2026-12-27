//! Open nodes past a date are told of in the one room `work.toml` names. The daemon looks every
//! 100 ms here, and every absence waits for a witness first. Every name here is made up.

use std::fs;

use super::Home;
use super::daemon::{Daemon, until};
use super::work_cmd::{change, db, home, step, waiting_on_decision};
use super::work_wake::vault_id;

/// Before the date every step here has, 2026-11-30, less than a day before it, and after it.
const BEFORE: &str = "2026-11-26T08:01:00Z";
const NEAR: &str = "2026-11-29T09:00:00Z";
const AFTER: &str = "2026-12-01T08:00:00Z";
const EVERY: (&str, &str) = ("BRAIN_TEST_SCHEDULED_EVERY_MS", "100");
const UTC: (&str, &str) = ("TZ", "UTC");

fn daemon(h: &Home, now: &str) -> Daemon {
    Daemon::start_at(h, now, &[EVERY, UTC])
}

fn name(h: &Home, text: &str) {
    fs::write(h.home.path().join("config/work.toml"), text).unwrap();
}

fn posts_in(h: &Home, room: &str) -> Vec<String> {
    let Ok(entries) = fs::read_dir(h.vault.path().join("rooms").join(room)) else {
        return Vec::new();
    };
    entries
        .map(|e| e.unwrap())
        // Not a writer's temporary file, which can go meanwhile.
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| fs::read_to_string(e.path()).unwrap())
        .collect()
}

fn told(h: &Home) -> Vec<String> {
    posts_in(h, "late")
}

/// Posts about late nodes said to be made, and those still owed.
fn rows(h: &Home) -> (i64, i64) {
    let sql = "SELECT count(posted_at), count(*) - count(posted_at) FROM work_late_posts";
    db(h)
        .query_row(sql, [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
}

/// Two blocked steps freed and told in turn: a look that began after this call is over. Once their
/// date is past, these steps can be told of as late too.
fn witness(h: &Home, d: &Daemon) {
    for _ in 0..2 {
        let (step, decision) = waiting_on_decision(h, "noor");
        change(h, "done", &decision, &[]);
        let words = format!("work:{step} is free");
        until(
            &words,
            || posts_in(h, "review").iter().any(|p| p.contains(&words)),
            || d.stderr(),
        );
        change(h, "drop", &step, &[]);
    }
}

fn about<'a>(posts: &'a [String], node: &str) -> Vec<&'a String> {
    posts.iter().filter(|p| p.contains(node)).collect()
}

#[test]
fn a_node_past_its_date_is_told_once_and_names_no_words_of_it() {
    let h = home();
    let node = step(&h, "print the menu", "sam");
    name(&h, "late_room = \"late\"\n");
    {
        let d = daemon(&h, BEFORE);
        witness(&h, &d);
        assert_eq!(told(&h), Vec::<String>::new());
    }
    for _ in 0..2 {
        let d = daemon(&h, AFTER);
        until(
            "the late post",
            || !about(&told(&h), &node).is_empty(),
            || d.stderr(),
        );
        witness(&h, &d);
    }
    let posts = told(&h);
    let one = about(&posts, &node);
    assert_eq!(one.len(), 1, "{posts:?}");
    let line = format!("work:{node} (owner sam) is past its target date, 2026-11-30 08:00 +00:00.");
    assert!(one[0].lines().any(|l| l == line), "{}", one[0]);
    assert!(
        one[0].contains("author: brain work (scheduled)"),
        "{}",
        one[0]
    );
    for secret in ["print the menu", "the bakery menu", "the menu is printed"] {
        assert!(!one[0].contains(secret), "{}", one[0]);
    }
}

#[test]
fn a_node_due_within_a_day_is_told_of_ahead_and_again_once_late() {
    let h = home();
    let node = step(&h, "print the menu", "sam");
    name(&h, "late_room = \"late\"\n");
    let ahead =
        format!("work:{node} (owner sam) reaches its target date, 2026-11-30 08:00 +00:00.");
    {
        let d = daemon(&h, NEAR);
        until(
            "the notice ahead",
            || !about(&told(&h), &node).is_empty(),
            || d.stderr(),
        );
        witness(&h, &d);
    }
    let posts = told(&h);
    let one = about(&posts, &node);
    assert_eq!(one.len(), 1, "{posts:?}");
    assert!(one[0].contains(&ahead), "{}", one[0]);
    for secret in ["print the menu", "the bakery menu", "the menu is printed"] {
        assert!(!one[0].contains(secret), "{}", one[0]);
    }
    let d = daemon(&h, AFTER);
    let passed =
        format!("work:{node} (owner sam) is past its target date, 2026-11-30 08:00 +00:00.");
    until(
        "the late post",
        || told(&h).iter().any(|p| p.contains(&passed)),
        || d.stderr(),
    );
    witness(&h, &d);
    assert_eq!(about(&told(&h), &node).len(), 2);
}

#[test]
fn with_no_room_named_nothing_is_posted_ahead_of_a_date() {
    let h = home();
    step(&h, "print the menu", "sam");
    let d = daemon(&h, NEAR);
    witness(&h, &d);
    assert_eq!(rows(&h), (0, 0));
    assert_eq!(told(&h), Vec::<String>::new());
}

#[test]
fn with_no_room_named_nothing_is_posted_and_naming_one_lists_them_in_one_post() {
    let h = home();
    let nodes = [
        step(&h, "print the menu", "sam"),
        step(&h, "choose the flour", "noor"),
    ];
    let d = daemon(&h, AFTER);
    witness(&h, &d);
    assert_eq!(rows(&h), (0, 0));
    assert_eq!(told(&h), Vec::<String>::new());
    name(&h, "late_room = \"late\"\n");
    until("the list", || !told(&h).is_empty(), || d.stderr());
    until("it recorded", || rows(&h) == (1, 0), || d.stderr());
    witness(&h, &d);
    let posts = told(&h);
    let both: Vec<&String> = posts
        .iter()
        .filter(|p| nodes.iter().any(|n| p.contains(n)))
        .collect();
    assert_eq!(both.len(), 1, "{posts:?}");
    assert!(nodes.iter().all(|n| both[0].contains(n)), "{}", both[0]);
}

#[test]
fn a_daemon_that_dies_after_the_post_and_before_its_record_posts_no_second() {
    let h = home();
    let node = step(&h, "print the menu", "sam");
    name(&h, "late_room = \"late\"\n");
    let gap = ("BRAIN_TEST_HELD_REMOVE_MS", "600000");
    let mut d = Daemon::start_at(&h, AFTER, &[EVERY, UTC, gap]);
    until("the late post", || !told(&h).is_empty(), || d.stderr());
    d.kill();
    assert_eq!(rows(&h), (0, 1));
    // Its node changes before the next daemon looks, and back: it was told all the same.
    let dropped = change(&h, "drop", &node, &[]);
    let d = daemon(&h, AFTER);
    until("the post recorded", || rows(&h) == (1, 0), || d.stderr());
    super::work_cmd::work(&h, &["undo", &dropped.batch]);
    witness(&h, &d);
    assert_eq!(about(&told(&h), &node).len(), 1);
}

#[test]
fn a_room_that_cannot_be_written_is_said_once_and_tried_again() {
    let h = home();
    let node = step(&h, "print the menu", "sam");
    h.put("rooms/late", "a file, not a room\n");
    name(&h, "late_room = \"late\"\n");
    let d = daemon(&h, AFTER);
    let said = || {
        let log = d.stderr();
        log.lines()
            .filter(|l| l.starts_with("late nodes: "))
            .count()
    };
    until("the room said", || said() > 0, || d.stderr());
    witness(&h, &d);
    let log = d.stderr();
    let ours = log.lines().filter(|l| l.starts_with("late nodes: "));
    let lines: Vec<&str> = ours.collect();
    let once: std::collections::HashSet<&&str> = lines.iter().collect();
    assert_eq!(lines.len(), once.len(), "{lines:?}");
    fs::remove_file(h.vault.path().join("rooms/late")).unwrap();
    until(
        "the late post",
        || !about(&told(&h), &node).is_empty(),
        || d.stderr(),
    );
    witness(&h, &d);
    assert_eq!(about(&told(&h), &node).len(), 1);
}

#[test]
fn a_file_that_cannot_be_used_is_said_and_posts_nothing() {
    let h = home();
    step(&h, "print the menu", "sam");
    name(&h, "late_room = \"Not A Room\"\n");
    let d = daemon(&h, AFTER);
    let said = || d.stderr().matches("work.toml cannot be used").count();
    until("the file said", || said() > 0, || d.stderr());
    witness(&h, &d);
    assert_eq!(said(), 1, "{}", d.stderr());
    assert_eq!(rows(&h), (0, 0));
}

#[test]
fn a_room_that_cannot_be_read_does_not_keep_another_from_being_told() {
    let h = home();
    let node = step(&h, "print the menu", "sam");
    h.put("rooms/late", "a file, not a room\n");
    name(&h, "late_room = \"late\"\n");
    let d = daemon(&h, AFTER);
    let said = || d.stderr().contains("late nodes: ");
    until("the room said", said, || d.stderr());
    name(&h, "late_room = \"bakery\"\n");
    until(
        "the late post in the room named since",
        || !about(&posts_in(&h, "bakery"), &node).is_empty(),
        || d.stderr(),
    );
    witness(&h, &d);
    assert_eq!(about(&posts_in(&h, "bakery"), &node).len(), 1);
}

#[test]
fn a_late_post_is_owed_in_one_vault_and_waits_for_it() {
    let h = home();
    let node = step(&h, "print the menu", "sam");
    h.put("rooms/late", "a file, not a room\n");
    name(&h, "late_room = \"late\"\n");
    let mut d = daemon(&h, AFTER);
    until("the post owed", || rows(&h) == (0, 1), || d.stderr());
    d.kill();
    fs::remove_file(h.vault.path().join("rooms/late")).unwrap();
    let vault: String = (db(&h))
        .query_row("SELECT vault FROM work_late_posts", [], |r| r.get(0))
        .unwrap();
    assert_eq!(vault, vault_id(&h));
    let set = |vault: &str| {
        let sql = "UPDATE work_late_posts SET vault = ?1 WHERE posted_at IS NULL";
        db(&h).execute(sql, [vault]).unwrap();
    };
    let elsewhere = "0194f000-0000-7000-8000-0000000000aa";
    set(elsewhere);
    let d = daemon(&h, AFTER);
    let waits = format!("it waits for vault {elsewhere}");
    until(
        "the wait said",
        || d.stderr().contains(&waits),
        || d.stderr(),
    );
    witness(&h, &d);
    assert_eq!(about(&told(&h), &node).len(), 0);
    set(&vault);
    until(
        "the late post",
        || !about(&told(&h), &node).is_empty(),
        || d.stderr(),
    );
}

/// While the room cannot be read, the post owed there may be made already.
#[test]
fn a_post_owed_in_a_room_that_cannot_be_read_is_kept_when_more_is_late() {
    let h = home();
    step(&h, "print the menu", "sam");
    h.put("rooms/late", "a file, not a room\n");
    name(&h, "late_room = \"late\"\n");
    let d = daemon(&h, AFTER);
    until("the post owed", || rows(&h) == (0, 1), || d.stderr());
    let ids = || -> Vec<String> {
        let db = db(&h);
        let mut st = db.prepare("SELECT id FROM work_late_posts").unwrap();
        let ids = st.query_map([], |r| r.get(0)).unwrap();
        ids.map(Result::unwrap).collect()
    };
    let first = ids().remove(0);
    let later = step(&h, "choose the flour", "noor");
    let told_of = || -> i64 {
        let sql = "SELECT count(*) FROM work_late WHERE node = ?1";
        db(&h).query_row(sql, [&later], |r| r.get(0)).unwrap()
    };
    until("the later one owed", || told_of() == 1, || d.stderr());
    assert!(ids().contains(&first));
}

#[cfg(unix)]
#[test]
fn a_post_with_nothing_late_left_goes_though_its_room_cannot_be_read() {
    use std::os::unix::fs::PermissionsExt;

    let h = home();
    let node = step(&h, "print the menu", "sam");
    let room = h.vault.path().join("rooms/lane-sam");
    fs::create_dir_all(&room).unwrap();
    let mode = |mode| fs::set_permissions(&room, fs::Permissions::from_mode(mode)).unwrap();
    mode(0o000);
    name(
        &h,
        "late_room = \"late\"\nlate_owner_room = \"lane-{owner}\"\n",
    );
    let d = daemon(&h, AFTER);
    // Said once the room was found shut, not only once the post was owed.
    let said = || d.stderr().contains("is not posted");
    until("the room said", said, || d.stderr());
    change(&h, "drop", &node, &[]);
    until("the post let go", || rows(&h) == (0, 0), || d.stderr());
    mode(0o700);
}

#[cfg(unix)]
#[test]
fn a_post_that_may_be_made_keeps_every_date_until_none_is_late() {
    use std::os::unix::fs::PermissionsExt;

    let h = home();
    let one = step(&h, "print the menu", "sam");
    let two = step(&h, "order the flour", "sam");
    let room = h.vault.path().join("rooms/lane-sam");
    fs::create_dir_all(&room).unwrap();
    let mode = |mode| fs::set_permissions(&room, fs::Permissions::from_mode(mode)).unwrap();
    mode(0o000);
    name(
        &h,
        "late_room = \"late\"\nlate_owner_room = \"lane-{owner}\"\n",
    );
    let d = daemon(&h, AFTER);
    let held = || -> i64 {
        let sql = "SELECT count(*) FROM work_late WHERE node IN (?1, ?2)";
        db(&h).query_row(sql, [&one, &two], |r| r.get(0)).unwrap()
    };
    let said = || d.stderr().contains("is not posted");
    until("the room said", said, || d.stderr());
    assert_eq!(held(), 2);
    change(&h, "drop", &one, &[]);
    witness(&h, &d);
    assert_eq!(held(), 2);
    change(&h, "drop", &two, &[]);
    until("the post let go", || held() == 0, || d.stderr());
    mode(0o700);
}

#[test]
fn the_owner_is_rung_in_their_own_room_before_the_named_one() {
    let h = home();
    let node = step(&h, "print the menu", "sam");
    fs::create_dir_all(h.vault.path().join("rooms/lane-sam")).unwrap();
    name(
        &h,
        "late_room = \"late\"\nlate_owner_room = \"lane-{owner}\"\n",
    );
    {
        let d = daemon(&h, AFTER);
        until(
            "the owner rung",
            || !about(&posts_in(&h, "lane-sam"), &node).is_empty(),
            || d.stderr(),
        );
        witness(&h, &d);
        assert_eq!(about(&told(&h), &node).len(), 0);
    }
    let d = daemon(&h, "2026-12-01T09:00:01Z");
    until(
        "the named room told",
        || !about(&told(&h), &node).is_empty(),
        || d.stderr(),
    );
    witness(&h, &d);
    assert_eq!(about(&told(&h), &node).len(), 1);
    assert_eq!(about(&posts_in(&h, "lane-sam"), &node).len(), 1);
}

#[cfg(unix)]
#[test]
fn an_owner_whose_room_is_missing_or_a_link_is_told_of_in_the_named_one_at_once() {
    let h = home();
    let missing = step(&h, "print the menu", "kim");
    let linked = step(&h, "order the flour", "ash");
    let elsewhere = h.home.path().join("elsewhere");
    let rooms = h.vault.path().join("rooms");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::create_dir_all(&rooms).unwrap();
    std::os::unix::fs::symlink(&elsewhere, rooms.join("lane-ash")).unwrap();
    name(
        &h,
        "late_room = \"late\"\nlate_owner_room = \"lane-{owner}\"\n",
    );
    let d = daemon(&h, AFTER);
    until(
        "both told in the named room",
        || {
            [&missing, &linked]
                .iter()
                .all(|n| !about(&told(&h), n).is_empty())
        },
        || d.stderr(),
    );
    assert!(!rooms.join("lane-kim").exists());
    assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
}
