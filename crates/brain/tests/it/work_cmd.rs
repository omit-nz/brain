//! `brain work` as a person or an agent types it. Every name here is made up.

use std::fs;
use std::path::PathBuf;

use brain_index::files;
use brain_platform::clock::{Clock, SystemClock};
use rusqlite::Connection;
use serde_json::json;

use super::Home;
use super::daemon::{Daemon, until};
use super::mcp::Mcp;

const NOW: &str = "2026-11-26T08:00:00Z";
const SOON: &str = "2026-11-27T08:00:00Z";
const DATE: &str = "2026-11-30T08:00:00Z";

/// Who types a command.
#[derive(Clone, Copy)]
enum As {
    Session(&'static str),
    Person,
    Nobody,
}

const ME: As = As::Session("s1");

fn home() -> Home {
    let h = Home::new();
    h.init();
    h.run(&["index"]);
    h
}

fn data(h: &Home) -> PathBuf {
    h.home.path().join("data")
}

fn db(h: &Home) -> Connection {
    Connection::open(data(h).join(files::BRAIN)).unwrap()
}

fn held(h: &Home) -> usize {
    fs::read_dir(data(h).join("room-scheduled")).map_or(0, |dir| {
        dir.filter(|f| {
            f.as_ref()
                .unwrap()
                .path()
                .extension()
                .is_some_and(|e| e == "json")
        })
        .count()
    })
}

fn run_at(h: &Home, who: As, at: &str, args: &[&str]) -> std::process::Output {
    let mut c = h.brain();
    c.args(["--now", at, "work"]).args(args);
    match who {
        As::Session(id) => {
            c.env("CLAUDE_CODE_SESSION_ID", id);
        }
        As::Person => {
            c.env("BRAIN_TEST_TERMINAL", "1");
        }
        As::Nobody => {}
    }
    c.output().unwrap()
}

fn work_as(h: &Home, who: As, args: &[&str]) -> String {
    let out = run_at(h, who, NOW, args);
    assert!(
        out.status.success(),
        "work {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn work(h: &Home, args: &[&str]) -> String {
    work_as(h, ME, args)
}

fn refused_as(h: &Home, who: As, args: &[&str]) -> String {
    let out = run_at(h, who, NOW, args);
    assert!(!out.status.success(), "work {args:?} passed");
    String::from_utf8(out.stderr).unwrap()
}

fn refused(h: &Home, args: &[&str]) -> String {
    refused_as(h, ME, args)
}

/// The node and the batch a change printed.
struct Wrote {
    node: String,
    batch: String,
}

fn wrote(out: &str) -> Wrote {
    let words: Vec<&str> = out.lines().next().unwrap().split_whitespace().collect();
    Wrote {
        node: words[0].into(),
        batch: words[4].into(),
    }
}

fn version(h: &Home, node: &str) -> String {
    let sql = "SELECT version FROM work_nodes WHERE id = ?1";
    let v: i64 = db(h).query_row(sql, [node], |r| r.get(0)).unwrap();
    v.to_string()
}

/// `brain work <verb> <node> --version <its own> <rest>`.
fn change_as(h: &Home, who: As, verb: &str, node: &str, rest: &[&str]) -> Wrote {
    let v = version(h, node);
    let mut args = vec![verb, node, "--version", &v];
    args.extend_from_slice(rest);
    wrote(&work_as(h, who, &args))
}

fn change(h: &Home, verb: &str, node: &str, rest: &[&str]) -> Wrote {
    change_as(h, ME, verb, node, rest)
}

fn add(h: &Home, title: &str, owner: &str) -> String {
    wrote(&work(
        h,
        &[
            "add",
            title,
            "--owner",
            owner,
            "--target",
            "the bakery menu",
            "--target-date",
            DATE,
            "--done-check",
            "the menu is printed",
        ],
    ))
    .node
}

/// A locked node of `owner`.
fn step(h: &Home, title: &str, owner: &str) -> String {
    let node = add(h, title, owner);
    change(h, "lock", &node, &[]);
    node
}

/// An active node of `owner` blocked on a reason.
fn blocked(h: &Home, title: &str, owner: &str, follow_up: &str) -> (String, Wrote) {
    let node = step(h, title, owner);
    change(h, "start", &node, &[]);
    let wrote = change(
        h,
        "block",
        &node,
        &[
            "--class",
            "tooling_access",
            "--by",
            "no printer",
            "--follow-up",
            follow_up,
            "--follow-up-room",
            "review",
        ],
    );
    (node, wrote)
}

/// A step blocked on a decision `asked` owns, and that decision.
fn waiting_on_decision(h: &Home, asked: &str) -> (String, String) {
    let decision = step(h, "which paper", asked);
    let node = step(h, "print the menu", "sam");
    change(h, "start", &node, &[]);
    change(
        h,
        "block",
        &node,
        &[
            "--class",
            "owner_decision",
            "--by",
            &decision,
            "--follow-up",
            SOON,
            "--follow-up-room",
            "review",
        ],
    );
    (node, decision)
}

#[test]
fn work_tables_exist_in_a_real_brain_db_after_daemon_start() {
    let h = Home::new();
    h.init();
    let daemon = Daemon::start_with(&h, &[]);
    until(
        "the work tables",
        || {
            let made = data(&h).join(files::BRAIN);
            made.exists()
                && db(&h)
                    .query_row("SELECT count(*) FROM work_nodes", [], |r| {
                        r.get::<_, i64>(0)
                    })
                    .is_ok()
        },
        || daemon.stderr(),
    );
}

#[test]
fn add_and_show_round_trip_every_field() {
    let h = home();
    let node = wrote(&work(
        &h,
        &[
            "add",
            "print the menu",
            "--tier",
            "full",
            "--due",
            DATE,
            "--owner",
            "sam",
            "--target",
            "the bakery menu",
            "--target-date",
            DATE,
            "--done-check",
            "the menu is printed",
        ],
    ))
    .node;
    let shown = work(&h, &["show", &node]);
    for said in [
        "print the menu",
        "v0",
        "queued",
        "owner: sam",
        "tier: full",
        "target: the bakery menu",
        "done when: the menu is printed",
        "due: ",
        "target date: ",
    ] {
        assert!(shown.contains(said), "{said} in {shown}");
    }
}

#[test]
fn open_prints_what_the_query_returns() {
    let h = home();
    let mine = step(&h, "print the menu", "sam");
    step(&h, "order paper", "noor");
    let shown = work(&h, &["open", "--owner", "sam"]);
    assert!(shown.starts_with("1 open, oldest last moved "), "{shown}");
    assert!(shown.contains(&mine) && shown.contains("v1"), "{shown}");
    assert!(!shown.contains("order paper"), "{shown}");
    assert_eq!(work(&h, &["open", "--owner", "ana"]), "0 open\n");
}

#[test]
fn open_all_names_each_owner() {
    let h = home();
    step(&h, "print the menu", "sam");
    step(&h, "order paper", "noor");
    let shown = work(&h, &["open", "--all"]);
    assert!(shown.starts_with("2 open"), "{shown}");
    assert!(shown.contains("sam") && shown.contains("noor"), "{shown}");
}

#[test]
fn show_prints_the_serves_chain() {
    let h = home();
    let step_one = step(&h, "print the menu", "sam");
    let promise = step(&h, "menus on the tables", "sam");
    change(&h, "link", &step_one, &["--serves", &promise]);
    let shown = work(&h, &["show", &step_one]);
    assert!(shown.contains("part of "), "{shown}");
    assert!(shown.contains("menus on the tables"), "{shown}");
}

#[test]
fn a_command_with_an_old_version_is_refused_with_the_node() {
    let h = home();
    let node = step(&h, "print the menu", "sam");
    let err = refused(&h, &["start", &node, "--version", "0"]);
    assert!(err.contains("version 1"), "{err}");
    assert!(err.contains("print the menu"), "{err}");
}

#[test]
fn block_schedules_one_held_post_and_unblock_cancels_it() {
    let h = home();
    let (node, _) = blocked(&h, "print the menu", "sam", SOON);
    assert_eq!(held(&h), 1);
    let shown = work(&h, &["open", "--all"]);
    assert!(!shown.contains("follow-up not scheduled"), "{shown}");
    change(&h, "unblock", &node, &[]);
    assert_eq!(held(&h), 0);
}

#[test]
fn block_with_failed_schedule_leaves_node_blocked_and_lists_it() {
    let h = home();
    let node = step(&h, "print the menu", "sam");
    change(&h, "start", &node, &[]);
    // A vault no held post could tell from another: the schedule fails, the block stands.
    fs::remove_file(h.vault.path().join(".brain")).unwrap();
    let v = version(&h, &node);
    let out = run_at(
        &h,
        ME,
        NOW,
        &[
            "block",
            &node,
            "--version",
            &v,
            "--class",
            "tooling_access",
            "--by",
            "no printer",
            "--follow-up",
            SOON,
            "--follow-up-room",
            "review",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    let said = wrote(&String::from_utf8(out.stdout).unwrap());
    assert_eq!(said.node, node);
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.contains("follow-up not scheduled"), "{err}");
    assert_eq!(held(&h), 0);
    let shown = work(&h, &["open", "--all"]);
    assert!(shown.contains("blocked"), "{shown}");
    assert!(shown.contains("follow-up not scheduled"), "{shown}");
}

#[test]
fn open_lists_a_node_whose_follow_up_was_not_scheduled() {
    let h = home();
    let (node, _) = blocked(&h, "print the menu", "sam", SOON);
    db(&h)
        .execute(
            "UPDATE work_nodes SET follow_up_post = '' WHERE id = ?1",
            [&node],
        )
        .unwrap();
    let shown = work(&h, &["open", "--all"]);
    assert!(shown.contains("follow-up not scheduled"), "{shown}");
    assert!(
        work(&h, &["show", &node]).contains("follow-up not scheduled"),
        "show says it too"
    );
}

#[test]
fn open_and_show_say_follow_up_past_due() {
    let h = home();
    let (node, _) = blocked(&h, "print the menu", "sam", SOON);
    db(&h)
        .execute(
            "UPDATE work_nodes SET follow_up_at = 1 WHERE id = ?1",
            [&node],
        )
        .unwrap();
    assert!(work(&h, &["open", "--all"]).contains("follow-up past due"));
    assert!(work(&h, &["show", &node]).contains("follow-up past due"));
}

#[test]
fn block_with_a_bad_room_name_blocks_nothing() {
    let h = home();
    let node = step(&h, "print the menu", "sam");
    change(&h, "start", &node, &[]);
    let v = version(&h, &node);
    let err = refused(
        &h,
        &[
            "block",
            &node,
            "--version",
            &v,
            "--class",
            "tooling_access",
            "--by",
            "no printer",
            "--follow-up",
            SOON,
            "--follow-up-room",
            "../elsewhere",
        ],
    );
    assert!(err.contains("not a room name"), "{err}");
    assert_eq!(version(&h, &node), v);
}

#[test]
fn await_refuses_a_bad_room_name() {
    let h = home();
    let node = step(&h, "print the menu", "sam");
    let v = version(&h, &node);
    let err = refused(
        &h,
        &[
            "await",
            &node,
            "--version",
            &v,
            "--room",
            "Review",
            "--author",
            "noor",
        ],
    );
    assert!(err.contains("not a room name"), "{err}");
    assert_eq!(version(&h, &node), v);
}

#[test]
fn await_prints_the_answer_line() {
    let h = home();
    let node = step(&h, "print the menu", "sam");
    let v = version(&h, &node);
    let shown = work(
        &h,
        &[
            "await",
            &node,
            "--version",
            &v,
            "--room",
            "review",
            "--author",
            "noor",
        ],
    );
    assert!(shown.contains(&format!("answered work:{node}")), "{shown}");
}

#[test]
fn await_arms_a_clear_without_raw_sql() {
    let h = home();
    let node = step(&h, "print the menu", "sam");
    change(
        &h,
        "await",
        &node,
        &["--room", "review", "--author", "noor"],
    );
    let shown = work(&h, &["show", &node]);
    assert!(
        shown.contains("noor") && shown.contains("review"),
        "{shown}"
    );
}

#[test]
fn await_refuses_an_author_no_post_could_carry() {
    let h = home();
    let node = step(&h, "print the menu", "sam");
    let v = version(&h, &node);
    let long = "n".repeat(61);
    for author in ["no\u{7}or", long.as_str()] {
        refused(
            &h,
            &[
                "await",
                &node,
                "--version",
                &v,
                "--room",
                "review",
                "--author",
                author,
            ],
        );
    }
    assert_eq!(version(&h, &node), v);
}

#[test]
fn a_wrong_room_is_taken_back_by_release_lock_await() {
    let h = home();
    let node = step(&h, "print the menu", "sam");
    change(&h, "await", &node, &["--room", "wrong", "--author", "noor"]);
    let other = step(&h, "order paper", "sam");
    change(&h, "link", &other, &["--blocks", &node]);
    change(&h, "release", &node, &[]);
    change(&h, "lock", &node, &[]);
    change(
        &h,
        "await",
        &node,
        &["--room", "review", "--author", "noor"],
    );
    let shown = work(&h, &["show", &node]);
    assert!(
        shown.contains("review") && !shown.contains("wrong"),
        "{shown}"
    );
}

#[test]
fn done_evidence_takes_only_an_adapter() {
    let h = home();
    let node = step(&h, "print the menu", "sam");
    let v = version(&h, &node);
    for evidence in ["room:abc", "hand:s2", "adapter:ci", "printed"] {
        refused(
            &h,
            &["done", &node, "--version", &v, "--evidence", evidence],
        );
    }
    assert_eq!(version(&h, &node), v);
    change(&h, "done", &node, &["--evidence", "adapter:shop:17"]);
}

#[test]
fn done_by_a_person_with_no_session_is_accepted() {
    let h = home();
    let node = step(&h, "print the menu", "sam");
    change_as(&h, As::Person, "done", &node, &[]);
    let evidence: String = db(&h)
        .query_row(
            "SELECT evidence FROM work_moves WHERE node = ?1 AND to_state = 'done'",
            [&node],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(evidence, "hand:person");
}

#[test]
fn show_says_who_closed_a_node() {
    let h = home();
    let by_agent = step(&h, "print the menu", "sam");
    change(&h, "done", &by_agent, &[]);
    let by_hand = step(&h, "order paper", "sam");
    change_as(&h, As::Person, "done", &by_hand, &[]);
    let by_nobody = step(&h, "cut paper", "sam");
    change_as(&h, As::Nobody, "drop", &by_nobody, &[]);
    for (node, said) in [
        (&by_agent, "closed by an agent session"),
        (&by_hand, "closed by a terminal"),
        (&by_nobody, "closed by an agent with no session"),
    ] {
        let shown = work(&h, &["show", node]);
        assert!(shown.contains(said), "{said}: {shown}");
    }
}

#[test]
fn a_close_is_never_printed_as_the_persons() {
    let h = home();
    let node = step(&h, "which paper", "sam");
    change_as(&h, As::Person, "done", &node, &[]);
    let shown = work_as(&h, As::Person, &["show", &node]);
    assert!(
        !shown.contains("by you") && !shown.contains("by sam"),
        "{shown}"
    );
}

#[test]
fn an_agents_close_of_a_decision_reads_not_answered_by_you() {
    let h = home();
    let (node, decision) = waiting_on_decision(&h, "ana");
    change(&h, "done", &decision, &[]);
    let said = "closed by an agent, not answered by you";
    let shown = work(&h, &["show", &decision]);
    assert!(shown.contains(said), "{shown}");
    let open = work(&h, &["open", "--owner", "sam"]);
    assert!(open.contains(&node) && open.contains(said), "{open}");
}

#[test]
fn a_session_cannot_undo_another_sessions_batch() {
    let h = home();
    let node = add(&h, "print the menu", "sam");
    let batch = change(&h, "lock", &node, &[]).batch;
    refused_as(&h, As::Session("s2"), &["undo", &batch]);
    work(&h, &["undo", &batch]);
}

#[test]
fn a_caller_with_no_session_and_no_terminal_undoes_nothing() {
    let h = home();
    let made = work_as(&h, As::Nobody, &["add", "print the menu"]);
    refused_as(&h, As::Nobody, &["undo", &wrote(&made).batch]);
}

#[test]
fn undo_of_add_says_the_node_is_gone() {
    let h = home();
    let made = wrote(&work(&h, &["add", "print the menu"]));
    let said = work(&h, &["undo", &made.batch]);
    assert!(said.contains(&format!("{}  is gone", made.node)), "{said}");
}

#[test]
fn a_scheduled_block_can_be_undone_and_its_post_is_cancelled() {
    let h = home();
    let (_, block) = blocked(&h, "print the menu", "sam", SOON);
    assert_eq!(held(&h), 1);
    work(&h, &["undo", &block.batch]);
    assert_eq!(held(&h), 0);
}

#[test]
fn unblock_after_the_nudge_fired_succeeds() {
    let h = home();
    let soon = SystemClock
        .now()
        .checked_add(jiff::SignedDuration::from_secs(3))
        .unwrap()
        .to_string();
    let node = step(&h, "print the menu", "sam");
    change(&h, "start", &node, &[]);
    let v = version(&h, &node);
    let out = h
        .brain()
        .env("CLAUDE_CODE_SESSION_ID", "s1")
        .args(["work", "block", &node, "--version", &v])
        .args(["--class", "tooling_access", "--by", "no printer"])
        .args(["--follow-up", &soon, "--follow-up-room", "review"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    {
        let daemon = Daemon::start_with(&h, &[("BRAIN_TEST_SCHEDULED_EVERY_MS", "100")]);
        until(
            "the nudge to be posted",
            || held(&h) == 0,
            || daemon.stderr(),
        );
    }
    change(&h, "unblock", &node, &[]);
}

/// The 1a acceptance: five steps, three closed by what happened, and `open` answers what is left.
#[test]
fn sam_sees_only_the_two_steps_still_open() {
    let h = home();
    let answered = step(&h, "choose the cover", "sam");
    change(
        &h,
        "await",
        &answered,
        &["--room", "review", "--author", "noor"],
    );
    let printed = step(&h, "print the leaflet", "sam");
    let ordered = step(&h, "order the flour sacks", "sam");
    let untouched = step(&h, "set the oven timer", "sam");
    let (held_up, decision) = waiting_on_decision(&h, "noor");
    change(
        &h,
        "await",
        &decision,
        &["--room", "review", "--author", "noor"],
    );

    let before = work(&h, &["open", "--owner", "sam"]);
    assert!(before.starts_with("5 open"), "{before}");

    change(&h, "done", &printed, &["--evidence", "adapter:shop:17"]);
    change(&h, "done", &ordered, &["--evidence", "adapter:shop:18"]);
    let answer = format!("Use the blue one.\nanswered work:{answered}");
    h.run(&[
        "--now",
        "2026-11-26T08:00:02Z",
        "room",
        "post",
        "--room",
        "review",
        "--as",
        "noor",
        &answer,
    ]);
    let d = Daemon::start_at(
        &h,
        "2026-11-26T08:01:00Z",
        &[("BRAIN_TEST_SCHEDULED_EVERY_MS", "100")],
    );
    until(
        "the answered step closed",
        || !work(&h, &["open", "--owner", "sam"]).contains(&answered),
        || d.stderr(),
    );

    let left = work(&h, &["open", "--owner", "sam"]);
    assert!(left.starts_with("2 open"), "{left}");
    let still = left.lines().find(|l| l.contains(&untouched)).unwrap();
    assert!(
        still.contains("locked") && !still.contains("blocked"),
        "{left}"
    );
    assert!(left.contains(&held_up), "{left}");
    assert!(
        left.contains(&format!("blocked on owner_decision {decision}")),
        "{left}"
    );
    for closed in [&answered, &printed, &ordered] {
        assert!(!left.contains(closed.as_str()), "{left}");
    }
}

/// A locked node of Sam's that closes on `on`.
fn asks(h: &Home, title: &str, on: &str) -> String {
    let node = wrote(&work(h, &add_asking(title, on))).node;
    change(h, "lock", &node, &[]);
    node
}

fn add_asking<'a>(title: &'a str, on: &'a str) -> [&'a str; 12] {
    [
        "add",
        title,
        "--closes-on",
        on,
        "--owner",
        "sam",
        "--target",
        "the flour order",
        "--target-date",
        DATE,
        "--done-check",
        "the flour is in the store room",
    ]
}

/// A daemon that asks at every tick, giving a program `limit` milliseconds.
fn asking(h: &Home, limit: &str) -> Daemon {
    Daemon::start_at(
        h,
        "2026-11-26T08:01:00Z",
        &[
            ("BRAIN_TEST_SCHEDULED_EVERY_MS", "100"),
            ("BRAIN_TEST_ASK_EVERY_MS", "0"),
            ("BRAIN_TEST_ASK_LIMIT_MS", limit),
        ],
    )
}

fn until_shown(h: &Home, d: &Daemon, node: &str, said: &str) {
    until(
        said,
        || work(h, &["show", node]).contains(said),
        || format!("{}{}", work(h, &["show", node]), d.stderr()),
    );
}

#[test]
fn a_claimed_close_of_a_node_that_asks_is_refused_to_everyone() {
    let h = home();
    let node = asks(&h, "the flour arrives", "shop:17");
    let v = version(&h, &node);
    for who in [ME, As::Person, As::Nobody] {
        for evidence in [&[][..], &["--evidence", "adapter:shop:17"]] {
            let args = [&["done", &node, "--version", &v], evidence].concat();
            let said = refused_as(&h, who, &args);
            assert!(said.contains("closes on shop:17"), "{said}");
        }
        let wait = ["await", &node, "--version", &v, "--room", "review"];
        let said = refused_as(&h, who, &[&wait[..], &["--author", "noor"]].concat());
        assert!(said.contains("closes on shop:17"), "{said}");
    }
    assert_eq!(version(&h, &node), v);
    let open = work(&h, &["open", "--all"]);
    assert!(
        open.contains("[closes on shop:17, not asked yet]"),
        "{open}"
    );
}

#[test]
fn the_same_reference_added_twice_names_the_node_that_holds_it() {
    let h = home();
    let node = asks(&h, "the flour arrives", "shop:17");
    let said = refused(&h, &add_asking("the flour, again", "shop:17"));
    assert!(said.contains(&node), "{said}");
    assert!(work(&h, &["open", "--all"]).starts_with("1 open"));
    refused(&h, &add_asking("no kind", "17"));
}

#[test]
fn a_kind_no_program_is_named_for_could_not_tell() {
    let h = home();
    let node = asks(&h, "the flour arrives", "shop:17");
    let answer = format!("answered work:{node}");
    h.run(&["room", "post", "--room", "review", "--as", "noor", &answer]);
    let d = asking(&h, "30000");
    let why = "could not tell: work-programs.toml names no program for shop";
    until_shown(&h, &d, &node, why);
    let open = work(&h, &["open", "--owner", "sam"]);
    assert!(open.starts_with("1 open") && open.contains(why), "{open}");
    until("it is said", || d.stderr().contains(why), || d.stderr());
    let mut m = Mcp::start(&h);
    for ask in [
        json!({"action": "open"}),
        json!({"action": "show", "node": node}),
    ] {
        let (said, err) = m.text("work", ask);
        assert!(!err, "{said}");
        assert!(said.contains(r#"closes_on="shop:17""#), "{said}");
        assert!(said.contains(&format!("asked=\"{why}")), "{said}");
    }
}

#[cfg(unix)]
mod programs {
    use super::super::connect::script;
    use super::*;

    /// A home whose shop is a program that says, of a reference, what the file by its name in
    /// `answers` holds, and writes down what it was given.
    fn shop() -> Home {
        let h = home();
        let at = h.home.path();
        fs::create_dir(at.join("answers")).unwrap();
        let program = at.join("brain-shop");
        let body = format!(
            "printf '%s|' \"$#\" \"$@\" >> '{0}/given'\nexec cat \"{0}/answers/$1\"",
            at.display()
        );
        script(&program, &body);
        name_program(&h, &program);
        h
    }

    fn name_program(h: &Home, program: &std::path::Path) {
        let file = h.home.path().join("config/work-programs.toml");
        fs::write(file, format!("shop = '{}'\n", program.display())).unwrap();
    }

    fn says(h: &Home, reference: &str, answer: &str) {
        let part = h.home.path().join("part");
        fs::write(&part, answer).unwrap();
        fs::rename(part, h.home.path().join("answers").join(reference)).unwrap();
    }

    #[test]
    fn only_the_programs_own_answer_closes_or_drops_a_node() {
        let h = shop();
        let flour = asks(&h, "the flour arrives", "shop:17");
        let sugar = asks(&h, "the sugar arrives", "shop:18");
        says(&h, "17", "not yet\n");
        says(&h, "18", "not yet\n");
        let bake = step(&h, "bake", "noor");
        change(&h, "start", &bake, &[]);
        let block = ["--class", "dependency", "--by", &sugar, "--follow-up"];
        let ask_again = [SOON, "--follow-up-room", "review"];
        change(&h, "block", &bake, &[&block[..], &ask_again].concat());

        let d = asking(&h, "30000");
        until_shown(&h, &d, &flour, "said not yet");
        let v = version(&h, &flour);
        for evidence in [&[][..], &["--evidence", "adapter:shop:17"]] {
            refused(&h, &[&["done", &flour, "--version", &v], evidence].concat());
        }
        assert!(work(&h, &["show", &flour]).contains("locked"));

        says(&h, "17", "done: signed for at 9\n");
        let read = "closed when brain asked: shop:17 said done: signed for at 9";
        until_shown(&h, &d, &flour, read);
        says(&h, "18", "never: sold out\n");
        until_shown(&h, &d, &sugar, "said never: sold out");
        let open = work(&h, &["open", "--all"]);
        assert!(open.starts_with("1 open"), "{open}");
        let waits = format!("blocked on dependency {sugar} (dropped)");
        assert!(open.contains(&waits), "{open}");
    }

    #[test]
    fn a_reference_is_one_argument_and_meets_no_shell() {
        let h = shop();
        let on = "$(touch gone); 17 *";
        let node = asks(&h, "the flour arrives", &format!("shop:{on}"));
        says(&h, on, "done: signed for\n");
        let d = asking(&h, "30000");
        until_shown(&h, &d, &node, "said done: signed for");
        let given = fs::read_to_string(h.home.path().join("given")).unwrap();
        assert_eq!(given, format!("1|{on}|"));
    }

    #[test]
    fn a_program_that_fails_or_hangs_closes_nothing_and_is_asked_again() {
        let h = shop();
        let node = asks(&h, "the flour arrives", "shop:17");
        // With no answer to read the shop's program fails.
        let d = asking(&h, "1500");
        until_shown(&h, &d, &node, "could not tell: its program failed");
        says(&h, "17", "done\n");
        until_shown(&h, &d, &node, "could not tell: its program said neither");
        let slow = h.home.path().join("slow");
        script(&slow, "echo 'done: too late'\nsleep 60");
        name_program(&h, &slow);
        until_shown(&h, &d, &node, "could not tell: its program took over");
        assert!(work(&h, &["open", "--all"]).starts_with("1 open"));

        name_program(&h, &h.home.path().join("brain-shop"));
        says(&h, "17", "done: signed for\n");
        until_shown(&h, &d, &node, "said done: signed for");
    }
}
