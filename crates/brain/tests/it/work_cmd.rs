//! `brain work` as a person or an agent types it. Every name here is made up.

use std::fs;
use std::path::PathBuf;

use brain_platform::clock::{Clock, SystemClock};
use rusqlite::Connection;

use super::Home;
use super::daemon::{Daemon, until};

const NOW: &str = "2026-11-26T08:00:00Z";
const SOON: &str = "2026-11-27T08:00:00Z";
const DATE: &str = "2026-11-30T08:00:00Z";

const TEST_EMBEDDER: (&str, &str) = ("BRAIN_TEST_EMBEDDER", "1");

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
    Connection::open(data(h).join(brain_work::FILE)).unwrap()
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
            "--guess",
            "1.5",
            "--waits-on",
            "person:noor",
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
fn the_work_file_is_made_by_a_daemons_start() {
    let h = Home::new();
    h.init();
    let daemon = Daemon::start_with(&h, &[TEST_EMBEDDER]);
    until(
        "the work tables",
        || {
            let made = data(&h).join(brain_work::FILE);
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
            "--guess",
            "1.5",
            "--waits-on",
            "client:the florist",
            "--kind",
            "printing",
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
        "guess: 1.5 h",
        "waits for: client:the florist",
        "kind: printing",
        "due: ",
        "target date: ",
    ] {
        assert!(shown.contains(said), "{said} in {shown}");
    }
}

#[test]
fn a_claim_with_no_guess_or_wait_is_refused_and_add_is_not() {
    let h = home();
    let bare = [
        "--owner",
        "sam",
        "--target",
        "the menu",
        "--done-check",
        "it is printed",
    ];
    let dates = ["--due", DATE, "--target-date", DATE];
    let node = wrote(&work(&h, &[&["add", "a node"][..], &bare, &dates].concat())).node;
    for verb in ["lock", "start"] {
        let on = [verb, &node, "--version", "0"];
        let said = refused(&h, &on);
        assert!(said.contains("a guess of the hours"), "{said}");
        let said = refused(&h, &[&on[..], &["--guess", "2"]].concat());
        assert!(said.contains("both missing"), "{said}");
        for guess in ["0", "0.001", "soon", "inf", "NaN"] {
            let said = refused(&h, &[&on[..], &["--guess", guess]].concat());
            assert!(said.contains("a number of hours above none"), "{said}");
        }
    }
    assert_eq!(version(&h, &node), "0");
    change(
        &h,
        "start",
        &node,
        &["--guess", "2", "--waits-on", "ci:nightly"],
    );
}

#[test]
fn guesses_prints_each_kind_of_finished_work() {
    let h = home();
    assert_eq!(work(&h, &["guesses"]), "0 finished\n");
    let at = |time: &str, args: &[&str]| {
        let out = run_at(&h, ME, time, args);
        assert!(out.status.success(), "{args:?}: {out:?}");
        wrote(&String::from_utf8(out.stdout).unwrap()).node
    };
    let node = add(&h, "print the menu", "sam");
    at(
        NOW,
        &["start", &node, "--version", "0", "--kind", "printing"],
    );
    let block = ["--class", "tooling_ci", "--by", "red", "--follow-up", SOON];
    let on = [
        "block",
        &node,
        "--version",
        "2",
        "--follow-up-room",
        "review",
    ];
    at("2026-11-26T09:00:00Z", &[&on[..], &block].concat());
    at(
        "2026-11-26T09:45:00Z",
        &["unblock", &node, "--version", "3"],
    );
    at("2026-11-26T11:00:00Z", &["done", &node, "--version", "4"]);
    let unstarted = step(&h, "order paper", "sam");
    change(&h, "done", &unstarted, &[]);
    assert_eq!(
        work(&h, &["guesses"]),
        "no kind: 1 finished, 1 not counted: no guess or never started\n\
         printing: 1 finished, guess 1.5 h, real 3 h, real/guess 2.00, blocked 0.75 h \
         (tooling_ci 0.75 h)\n"
    );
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

/// Dropping the decision leaves the step blocked, with no move out of `blocked` to judge by.
#[test]
fn an_agents_drop_of_a_decision_reads_not_answered_by_you() {
    let h = home();
    let (_, decision) = waiting_on_decision(&h, "ana");
    change(&h, "drop", &decision, &[]);
    let shown = work(&h, &["show", &decision]);
    let said = "closed by an agent, not answered by you";
    assert!(shown.contains(said), "{shown}");
}

/// `unblock` takes the edge away, and the question was asked all the same.
#[test]
fn a_decision_closed_after_the_unblock_reads_not_answered_by_you() {
    let h = home();
    let (node, decision) = waiting_on_decision(&h, "ana");
    change(&h, "unblock", &node, &[]);
    change(&h, "done", &decision, &[]);
    let shown = work(&h, &["show", &decision]);
    let said = "closed by an agent, not answered by you";
    assert!(shown.contains(said), "{shown}");
}

#[test]
fn a_dependency_is_not_a_decision_for_a_later_decision_on_the_same_step() {
    let h = home();
    let paper = step(&h, "order the paper", "sam");
    let node = step(&h, "print the menu", "sam");
    change(&h, "link", &paper, &["--blocks", &node]);
    change(&h, "done", &paper, &[]);
    change(&h, "start", &node, &[]);
    let asked = step(&h, "which paper", "ana");
    let rest = [
        "--class",
        "owner_decision",
        "--by",
        &asked,
        "--follow-up",
        SOON,
        "--follow-up-room",
        "review",
    ];
    change(&h, "block", &node, &rest);
    change(&h, "done", &asked, &[]);
    let shown = work(&h, &["show", &paper]);
    assert!(!shown.contains("not answered by you"), "{shown}");
}

/// A block taken back never asked anyone.
#[test]
fn a_decision_whose_block_was_undone_is_not_one() {
    let h = home();
    let decision = step(&h, "which paper", "ana");
    let node = step(&h, "print the menu", "sam");
    change(&h, "start", &node, &[]);
    let rest = [
        "--class",
        "owner_decision",
        "--by",
        &decision,
        "--follow-up",
        SOON,
        "--follow-up-room",
        "review",
    ];
    let wrote = change(&h, "block", &node, &rest);
    work(&h, &["undo", &wrote.batch]);
    change(&h, "done", &decision, &[]);
    let shown = work(&h, &["show", &decision]);
    assert!(!shown.contains("not answered by you"), "{shown}");
}

#[test]
fn a_cancelled_follow_up_reads_as_not_scheduled() {
    let h = home();
    let (node, _) = blocked(&h, "print the menu", "sam", SOON);
    let id = held_id(&h);
    h.run(&["room", "cancel", &format!("{id}.json")]);
    let shown = work(&h, &["show", &node]);
    assert!(shown.contains("follow-up not scheduled"), "{shown}");
}

/// The page that says how to remove everything names each place the graph is kept.
#[test]
fn the_removal_list_names_every_store_of_the_graph() {
    let page = include_str!("../../../../docs/traces.md");
    for name in [
        "`work.db`",
        "`work-copies`",
        "`room-scheduled`",
        "`work.db.unreadable-*`",
    ] {
        assert!(page.contains(name), "{name}");
    }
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
        let daemon = Daemon::start_with(
            &h,
            &[TEST_EMBEDDER, ("BRAIN_TEST_SCHEDULED_EVERY_MS", "100")],
        );
        until(
            "the nudge to be posted",
            || held(&h) == 0,
            || daemon.stderr(),
        );
    }
    let v = version(&h, &node);
    let out = run_at(&h, ME, NOW, &["unblock", &node, "--version", &v]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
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
        &[TEST_EMBEDDER, ("BRAIN_TEST_SCHEDULED_EVERY_MS", "100")],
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

// The listed names, through the commands and the person's own list.

/// Lists a made up client. No room is guarded but `elsewhere`; the list's path.
fn list_a_client(h: &Home) -> PathBuf {
    let list = h.home.path().join("clients/one/names.txt");
    fs::create_dir_all(list.parent().unwrap()).unwrap();
    fs::write(&list, "Zorblat Widgets\n").unwrap();
    let guard = format!(
        "guarded = ['elsewhere']\nnames_lists = ['{}']\n",
        list.display()
    );
    fs::write(h.home.path().join("config/rooms-guard.toml"), guard).unwrap();
    list
}

/// Every row of the graph and its log, and every held post.
fn everything(h: &Home) -> (i64, usize) {
    let sql = "SELECT (SELECT total(version + 1) FROM work_nodes)
                    + (SELECT count(*) FROM work_moves) + (SELECT count(*) FROM work_clears)
                    + (SELECT count(*) FROM batches) + (SELECT count(*) FROM changes)";
    let rows: f64 = db(h).query_row(sql, [], |r| r.get(0)).unwrap();
    (rows as i64, held(h))
}

#[track_caller]
fn refused_for_the_name(h: &Home, args: &[&str]) {
    let before = everything(h);
    let said = refused(h, args);
    assert!(said.contains("refused: names a client in"), "{said}");
    assert!(!said.to_lowercase().contains("zorblat"), "{said}");
    assert_eq!(everything(h), before);
}

#[test]
fn a_listed_name_is_refused_in_every_field_a_command_takes() {
    let h = home();
    let node = step(&h, "print the menu", "sam");
    change(&h, "start", &node, &[]);
    list_a_client(&h);
    let named = "the zorblat-widgets job";
    refused_for_the_name(&h, &["add", named]);
    for flag in [
        "--owner",
        "--target",
        "--done-check",
        "--waits-on",
        "--kind",
    ] {
        refused_for_the_name(&h, &["add", "a node", flag, named]);
    }
    let at = version(&h, &node);
    let on = |verb: &'static str, rest: &[&'static str]| {
        let mut args = vec![
            verb.to_string(),
            node.clone(),
            "--version".into(),
            at.clone(),
        ];
        args.extend(rest.iter().map(|s| s.to_string()));
        args
    };
    for args in [
        on(
            "block",
            &[
                "--class",
                "tooling_access",
                "--by",
                "Zorblat Widgets has the key",
                "--follow-up",
                SOON,
                "--follow-up-room",
                "review",
            ],
        ),
        on(
            "block",
            &[
                "--class",
                "tooling_access",
                "--by",
                "no printer",
                "--follow-up",
                SOON,
                "--follow-up-room",
                "zorblat-widgets",
            ],
        ),
        on("await", &["--room", "zorblat-widgets", "--author", "noor"]),
        on(
            "await",
            &["--room", "review", "--author", "Zorblat Widgets"],
        ),
        on("done", &["--evidence", "adapter:shop:zorblat widgets"]),
    ] {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        refused_for_the_name(&h, &args);
    }
    // Control: the same writes with no listed name go in.
    change(
        &h,
        "await",
        &node,
        &["--room", "review", "--author", "noor"],
    );
    change(&h, "done", &node, &["--evidence", "adapter:shop:17"]);
}

/// What is refused before the graph is asked is not repeated either.
#[test]
fn a_malformed_field_is_refused_without_being_repeated() {
    let h = home();
    let node = step(&h, "print the menu", "sam");
    let v = version(&h, &node);
    for rest in [
        ["await", "--room", "Zorblat Widgets", "--author", "noor"].as_slice(),
        &["done", "--evidence", "Zorblat Widgets"],
        &["done", "--evidence", "adapter:Zorblat Widgets"],
    ] {
        let mut args = vec![rest[0], &node, "--version", &v];
        args.extend_from_slice(&rest[1..]);
        let said = refused(&h, &args);
        assert!(!said.contains("Zorblat"), "{said}");
    }
}

#[test]
fn a_list_that_cannot_be_used_refuses_every_write_and_no_read() {
    let h = home();
    let node = step(&h, "print the menu", "sam");
    let list = list_a_client(&h);
    fs::remove_file(&list).unwrap();
    let said = refused(&h, &["add", "a node"]);
    assert!(said.contains("is missing, empty or unreadable"), "{said}");
    fs::write(h.home.path().join("config/rooms-guard.toml"), "guarded =").unwrap();
    let said = refused(&h, &["drop", &node, "--version", "1"]);
    assert!(said.contains("cannot be used"), "{said}");
    assert!(work(&h, &["open", "--all"]).starts_with("1 open"));
}

/// The graph is no part of the index: a `work.db` this brain cannot open costs the graph alone.
#[test]
fn a_work_file_from_a_newer_brain_stops_no_pass() {
    let h = home();
    let newer = "UPDATE meta SET value = '99' WHERE key = 'schema_version'";
    db(&h).execute(newer, []).unwrap();
    h.put("a.md", "the quokka is fed\n");
    let out = h.brain().arg("index").output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("the work graph is off: "), "{err}");
    assert!(String::from_utf8_lossy(&out.stdout).contains("1 added"));
    assert!(refused(&h, &["open", "--all"]).contains("newer than this brain"));
}

/// After an update the old daemon still runs and makes no `work.db`: asking again never helps, and a
/// script must not take the change as stored.
#[test]
fn a_change_with_no_graph_to_store_it_in_fails_and_says_what_to_do() {
    let h = home();
    for end in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(data(&h).join(format!("{}{end}", brain_work::FILE)));
    }
    for args in [&["add", "print the menu"][..], &["open", "--all"]] {
        let out = run_at(&h, ME, NOW, args);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout), "");
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(said.contains("nothing was read or stored"), "{said}");
        assert!(said.contains("stop it and start it again"), "{said}");
    }
    // What it says to do with no daemon is enough.
    h.run(&["index"]);
    work(&h, &["add", "print the menu"]);
}

#[test]
fn an_undo_that_blocks_a_node_again_says_nothing_will_ask() {
    let h = home();
    let (node, _) = blocked(&h, "print the menu", "sam", SOON);
    let unblocked = change(&h, "unblock", &node, &[]);
    let out = run_at(&h, ME, NOW, &["undo", &unblocked.batch]);
    assert!(out.status.success(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("follow-up not scheduled"), "{said}");
    assert_eq!(held(&h), 0);
}

/// The one held post, by its id.
fn held_id(h: &Home) -> String {
    let file = fs::read_dir(data(h).join("room-scheduled")).unwrap().next();
    let path = file.unwrap().unwrap().path();
    path.file_stem().unwrap().to_str().unwrap().to_string()
}

#[test]
fn a_follow_up_that_cannot_be_cancelled_is_named() {
    let h = home();
    let (node, _) = blocked(&h, "print the menu", "sam", SOON);
    let id = held_id(&h);
    fs::remove_file(data(&h).join("room-scheduled").join(format!("{id}.json"))).unwrap();
    let v = version(&h, &node);
    let out = run_at(&h, ME, NOW, &["unblock", &node, "--version", &v]);
    assert!(out.status.success(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    let want = format!("the follow-up post {id} was not cancelled");
    assert!(said.contains(&want), "{said}");
}

/// The block sets no word that is listed, so it goes in; the post would say the owner's name.
#[test]
fn a_follow_up_naming_an_owner_listed_since_is_not_held() {
    let h = home();
    let node = step(&h, "print the menu", "Zorblat Widgets");
    change(&h, "start", &node, &[]);
    list_a_client(&h);
    let v = version(&h, &node);
    let mut args = vec!["block", &node, "--version", &v, "--class", "tooling_access"];
    args.extend([
        "--by",
        "no printer",
        "--follow-up",
        SOON,
        "--follow-up-room",
        "review",
    ]);
    let out = run_at(&h, ME, NOW, &args);
    assert!(out.status.success(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        said.contains("follow-up not scheduled: refused: names a client"),
        "{said}"
    );
    assert!(!said.to_lowercase().contains("zorblat"), "{said}");
    assert_eq!(held(&h), 0);
    change(&h, "drop", &node, &[]);
}

#[test]
fn a_running_daemon_copies_the_graph_and_a_lost_one_comes_back() {
    let h = home();
    let node = add(&h, "print the menu", "sam");
    let copies = data(&h).join("work-copies");
    {
        let d = Daemon::start_with(&h, &[TEST_EMBEDDER]);
        until(
            "a copy of the graph",
            || {
                fs::read_dir(&copies).is_ok_and(|mut dir| {
                    dir.any(|f| !f.unwrap().file_name().to_string_lossy().contains(".tmp."))
                })
            },
            || d.stderr(),
        );
    }
    fs::write(data(&h).join(brain_work::FILE), "not a database").unwrap();
    let out = h.brain().arg("index").output().unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        said.contains("brain restored the work graph from its copy of "),
        "{said}"
    );
    assert!(work(&h, &["open", "--all"]).contains(&node));
    let status = h.run(&["status"]);
    assert!(
        status.contains("set it aside as work.db.unreadable-"),
        "{status}"
    );
}

/// Each marker of an agent is enough, whatever it holds, at a terminal too.
#[test]
fn a_marked_caller_is_an_agent_at_a_terminal_too() {
    let h = home();
    let theirs = change(&h, "lock", &add(&h, "order paper", "noor"), &[]).batch;
    let marked = |marker: (&str, &str), args: &[&str]| {
        let mut c = h.brain();
        c.args(["--now", NOW, "work"]).args(args);
        c.env("BRAIN_TEST_TERMINAL", "1").env(marker.0, marker.1);
        c.output().unwrap()
    };
    for marker in [
        ("CLAUDE_CODE_SESSION_ID", "not a session"),
        ("CLAUDE_CODE_SESSION_ID", ""),
        ("CLAUDECODE", "1"),
        ("CODEX_SANDBOX", "seatbelt"),
        ("CODEX_SESSION_ID", "s7"),
        ("CODEX_THREAD_ID", "t7"),
    ] {
        let node = step(&h, "print the menu", "sam");
        let v = version(&h, &node);
        let done = marked(marker, &["done", &node, "--version", &v]);
        assert!(done.status.success(), "{marker:?}: {done:?}");
        let shown = work(&h, &["show", &node]);
        assert!(shown.contains("closed by an agent"), "{marker:?}: {shown}");
        let undone = marked(marker, &["undo", &theirs]);
        assert_eq!(undone.status.code(), Some(1), "{marker:?}");
        let said = String::from_utf8_lossy(&undone.stderr);
        assert!(said.contains("another writer's to undo"), "{said}");
    }
    // Control: with none, the terminal is a person's, who may undo any.
    work_as(&h, As::Person, &["undo", &theirs]);
}
