//! `brain work` as a person or an agent types it. Every name here is made up.

use std::fs;
use std::path::PathBuf;

use brain_index::db::{self, Durability};
use brain_index::files;
use brain_platform::clock::{Clock, SystemClock};
use brain_work::BRAIN_WORK_MIGRATIONS;
use rusqlite::types::Value;
use rusqlite::{Connection, OpenFlags};

use super::Home;
use super::daemon::{Daemon, until};

const NOW: &str = "2026-11-26T08:00:00Z";
const SOON: &str = "2026-11-27T08:00:00Z";
const DATE: &str = "2026-11-30T08:00:00Z";
const WAIT: &str = "the printer proof";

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
    change(h, "lock", &node, &["--waits-for", WAIT]);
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
fn a_lock_with_no_date_says_what_it_waits_for_on_one_line() {
    let h = home();
    let node = wrote(&work(
        &h,
        &[
            "add",
            "print the menu",
            "--owner",
            "sam",
            "--target",
            "the bakery menu",
            "--done-check",
            "the menu is printed",
        ],
    ))
    .node;
    let err = refused(&h, &["lock", &node, "--version", "0"]);
    assert!(err.contains("--waits-for"), "{err}");
    change(&h, "lock", &node, &["--waits-for", "the printer\nproof"]);
    for shown in [work(&h, &["open", "--all"]), work(&h, &["show", &node])] {
        assert!(shown.contains("[waits for the printer proof]"), "{shown}");
        assert!(
            !shown.contains("past its date") && !shown.contains("target date"),
            "{shown}"
        );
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
    change(&h, "lock", &node, &["--waits-for", WAIT]);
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
    let batch = change(&h, "lock", &node, &["--waits-for", WAIT]).batch;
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
    let v = version(&h, &node);
    let out = run_at(&h, ME, NOW, &["unblock", &node, "--version", &v]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
}

/// The id of the vault, as its mark holds it.
fn vault_id(h: &Home) -> String {
    let mark = fs::read_to_string(h.vault.path().join(".brain")).unwrap();
    mark.split('"').nth(1).unwrap().to_string()
}

#[test]
fn a_block_keeps_the_room_and_vault_to_ask_again_in() {
    let h = home();
    let (node, _) = blocked(&h, "print the menu", "sam", SOON);
    let sql = "SELECT follow_up_room, follow_up_vault FROM work_nodes WHERE id = ?1";
    let kept: (String, String) = db(&h)
        .query_row(sql, [&node], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert_eq!(kept, ("review".to_string(), vault_id(&h)));
}

#[test]
fn an_undo_that_blocks_nodes_again_holds_a_post_for_each() {
    let h = home();
    let (node, _) = blocked(&h, "print the menu", "sam", SOON);
    let unblocked = change(&h, "unblock", &node, &[]);
    assert_eq!(held(&h), 0);
    work(&h, &["undo", &unblocked.batch]);
    assert_eq!(held(&h), 1);

    // The node the undo names is the decision: the one it blocks again is another.
    let (step, decision) = waiting_on_decision(&h, "noor");
    let done = change(&h, "done", &decision, &[]);
    assert_eq!(held(&h), 1);
    let out = run_at(&h, ME, NOW, &["undo", &done.batch]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
    assert_eq!(held(&h), 2);
    assert!(!work(&h, &["show", &step]).contains("follow-up not scheduled"));
    // It is that node's own post: it goes when the node does.
    change(&h, "unblock", &step, &[]);
    assert_eq!(held(&h), 1);
}

#[test]
fn an_undo_past_the_time_to_ask_again_names_the_node() {
    let h = home();
    let (step, decision) = waiting_on_decision(&h, "noor");
    let done = change(&h, "done", &decision, &[]);
    let out = run_at(&h, ME, "2026-11-28T08:00:00Z", &["undo", &done.batch]);
    assert!(out.status.success(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("follow-up not scheduled"), "{said}");
    assert!(said.contains(&step), "{said}");
    assert_eq!(held(&h), 0);
}

#[test]
fn an_undo_in_another_vault_holds_no_post_and_says_why() {
    let h = home();
    let (step, decision) = waiting_on_decision(&h, "noor");
    let done = change(&h, "done", &decision, &[]);
    let path = h.vault.path().join(".brain");
    let mark = fs::read_to_string(&path).unwrap();
    let other = mark.replace(&vault_id(&h), "0194f000-0000-7000-8000-0000000000aa");
    fs::write(&path, other).unwrap();
    let out = run_at(&h, ME, NOW, &["undo", &done.batch]);
    assert!(out.status.success(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("it was blocked in another vault"), "{said}");
    assert!(said.contains(&step), "{said}");
    assert_eq!(held(&h), 0);
}

/// A node blocked before brain kept the room: nothing says where to ask.
#[test]
fn an_undo_with_no_room_kept_names_the_node() {
    let h = home();
    let (node, _) = blocked(&h, "print the menu", "sam", SOON);
    let forget = "UPDATE work_nodes SET follow_up_room = '', follow_up_vault = '' WHERE id = ?1";
    db(&h).execute(forget, [&node]).unwrap();
    let unblocked = change(&h, "unblock", &node, &[]);
    let out = run_at(&h, ME, NOW, &["undo", &unblocked.batch]);
    assert!(out.status.success(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("follow-up not scheduled"), "{said}");
    assert!(said.contains(&node), "{said}");
    assert_eq!(held(&h), 0);
}

/// A node blocked with its room kept and no vault is asked about again in this one.
#[test]
fn an_undo_asks_again_where_no_vault_was_kept() {
    let h = home();
    let (node, _) = blocked(&h, "print the menu", "sam", SOON);
    let forget = "UPDATE work_nodes SET follow_up_vault = '' WHERE id = ?1";
    db(&h).execute(forget, [&node]).unwrap();
    let unblocked = change(&h, "unblock", &node, &[]);
    assert_eq!(held(&h), 0);
    let out = run_at(&h, ME, NOW, &["undo", &unblocked.batch]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
    assert_eq!(held(&h), 1);
}

/// The write is in, and nothing read after it is of a node the undo did not block again.
#[test]
fn an_undo_stands_beside_a_node_that_cannot_be_read() {
    let h = home();
    let (node, _) = blocked(&h, "print the menu", "sam", SOON);
    let paper = step(&h, "order paper", "sam");
    change(&h, "link", &node, &["--serves", &paper]);
    let unblocked = change(&h, "unblock", &node, &[]);
    // Read to show the node beside it, and by nothing that writes that one.
    let spoil = "UPDATE work_nodes SET title = CAST(x'ff' AS TEXT) WHERE id = ?1";
    db(&h).execute(spoil, [&paper]).unwrap();
    let out = run_at(&h, ME, NOW, &["undo", &unblocked.batch]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
    assert_eq!(held(&h), 1);
}

/// The one held post, by its id.
fn held_id(h: &Home) -> String {
    let file = fs::read_dir(data(h).join("room-scheduled")).unwrap().next();
    let path = file.unwrap().unwrap().path();
    path.file_stem().unwrap().to_str().unwrap().to_string()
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

/// A release before the graph held posts too. Until its record is taken up there is no graph to
/// tell, and nothing to say of it.
#[test]
fn a_cancel_before_there_is_a_graph_says_nothing_of_it() {
    let h = home();
    let post = ["room", "post", "--room", "review", "--as", "sam", "--at"];
    h.run(&[&["--now", NOW], &post[..], &[SOON, "order paper"]].concat());
    fs::remove_file(data(&h).join(files::BRAIN_MADE)).unwrap();
    let cancel = ["room", "cancel", &held_id(&h)];
    let out = h.brain().args(cancel).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
    assert_eq!(held(&h), 0);
}

/// The graph of a release before this one may hold the post, and cannot be told yet.
#[test]
fn a_cancel_before_the_old_graph_is_taken_up_says_so() {
    let h = home();
    let post = ["room", "post", "--room", "review", "--as", "sam", "--at"];
    h.run(&[&["--now", NOW], &post[..], &[SOON, "order paper"]].concat());
    fs::remove_file(data(&h).join(files::BRAIN_MADE)).unwrap();
    fs::write(data(&h).join(files::WORK), "").unwrap();
    let cancel = ["room", "cancel", &held_id(&h)];
    let out = h.brain().args(cancel).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("still says"), "{said}");
    assert_eq!(held(&h), 0);
}

/// A link takes no node into `blocked`, so undoing it brings back no reminder.
#[test]
fn an_undo_of_a_link_leaves_a_cancelled_follow_up_cancelled() {
    let h = home();
    let (node, _) = blocked(&h, "print the menu", "sam", SOON);
    h.run(&["room", "cancel", &held_id(&h)]);
    let paper = step(&h, "order paper", "sam");
    let linked = change(&h, "link", &node, &["--serves", &paper]);
    let out = run_at(&h, ME, NOW, &["undo", &linked.batch]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
    assert_eq!(held(&h), 0);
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

/// The first column of each row of `sql`.
fn texts(conn: &Connection, sql: &str) -> Vec<String> {
    let mut st = conn.prepare(sql).unwrap();
    let found = st.query_map([], |r| r.get(0)).unwrap();
    found.map(Result::unwrap).collect()
}

/// The work graph `conn` holds: its tables as declared, the steps run for it, and every row.
fn work_held(conn: &Connection) -> (Vec<String>, Vec<Vec<Value>>) {
    let mut declared = texts(
        conn,
        "SELECT sql FROM sqlite_master WHERE tbl_name LIKE 'work!_%' ESCAPE '!'
            AND sql IS NOT NULL ORDER BY name",
    );
    declared.extend(texts(
        conn,
        "SELECT id FROM schema_migrations WHERE namespace = 'work' ORDER BY id",
    ));
    let mut rows = Vec::new();
    for table in ["pools", "nodes", "edges", "moves", "clears"] {
        let sql = format!("SELECT * FROM work_{table} ORDER BY 1");
        let mut st = conn.prepare(&sql).unwrap();
        let n = st.column_count();
        let found = st.query_map([], |r| (0..n).map(|i| r.get(i)).collect());
        let before = rows.len();
        rows.extend(found.unwrap().map(Result::<Vec<Value>, _>::unwrap));
        assert!(rows.len() > before, "work_{table} holds no row");
    }
    (declared, rows)
}

/// A writer's start keeps a copy of `brain.db` before it makes the nodes' table again.
#[test]
fn the_upgrade_that_remakes_the_nodes_leaves_a_copy_of_them_as_they_were() {
    let h = home();
    let brain = data(&h).join(files::BRAIN);
    // The work graph as the first step alone leaves it, in use. Every table of it goes, so that
    // one a later step makes can be made again.
    let tables = texts(
        &db(&h),
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name LIKE 'work!_%' ESCAPE '!'",
    );
    let drops: String = tables.iter().map(|t| format!("DROP TABLE {t};")).collect();
    db(&h)
        .execute_batch(&format!(
            "PRAGMA foreign_keys = OFF; {drops}
             DELETE FROM schema_migrations WHERE namespace = 'work';"
        ))
        .unwrap();
    drop(db::open(&brain, &BRAIN_WORK_MIGRATIONS.first(1), Durability::Full).unwrap());
    db(&h)
        .execute_batch(
            "INSERT INTO work_pools VALUES ('p', 'reviewers', 'human', 3);
             INSERT INTO work_nodes(id, title, state, pool, owner, target, target_date,
                                    done_check, version, created_at)
             VALUES ('oven', 'which oven', 'locked', 'p', 'noor', 'the new oven', 10,
                     'an answer', 3, 1);
             INSERT INTO work_nodes(id, title, created_at) VALUES ('menu', 'print the menu', 2);
             INSERT INTO work_edges VALUES ('e', 'oven', 'menu', 'blocks');
             INSERT INTO work_moves(id, node, from_state, to_state, at, batch)
             VALUES ('m', 'oven', 'queued', 'locked', 5, 'b');
             INSERT INTO work_clears VALUES ('oven', 'bakery', 'noor', 7);",
        )
        .unwrap();
    let before = work_held(&db(&h));
    let count = "SELECT count(*) FROM schema_migrations";
    let ran: i64 = db(&h).query_row(count, [], |r| r.get(0)).unwrap();

    h.run(&["index"]);

    let copy = data(&h).join(format!("{}.v{ran}", files::BRAIN));
    let copy = Connection::open_with_flags(&copy, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(work_held(&copy), before);
    // And the graph itself was upgraded.
    let (declared, rows) = work_held(&db(&h));
    assert!(declared.iter().any(|s| s == "0002_waits"), "{declared:?}");
    assert_eq!(rows.len(), before.1.len());
}

/// Guards one room with a list of one name, which the graph refuses in no room's case.
fn listing(h: &Home) -> PathBuf {
    let list = h.home.path().join("config/names.txt");
    fs::write(&list, "Zorblat\n").unwrap();
    let guard = format!(
        "guarded = ['bot-inbox']\nnames_lists = ['{}']\n",
        list.display()
    );
    fs::write(h.home.path().join("config/rooms-guard.toml"), guard).unwrap();
    list
}

fn nodes(h: &Home) -> i64 {
    let sql = "SELECT count(*) FROM work_nodes";
    db(h).query_row(sql, [], |r| r.get(0)).unwrap()
}

#[test]
fn work_refuses_a_listed_name_and_never_says_it() {
    let h = home();
    let node = add(&h, "print the menu", "sam");
    listing(&h);
    let v = version(&h, &node);
    let on: &[&str] = &[&node, "--version", &v];
    let tries: [Vec<&str>; 6] = [
        vec!["add", "print the Zorblat menu"],
        vec!["add", "print the menu", "--owner", "Zorblat"],
        [
            &["await"][..],
            on,
            &["--room", "zorblat", "--author", "noor"],
        ]
        .concat(),
        [
            &["await"][..],
            on,
            &["--room", "review", "--author", "Zorblat"],
        ]
        .concat(),
        [&["link"][..], on, &["--blocks", "Zorblat"]].concat(),
        [&["start"][..], on, &["--target", "the Zorblat menu"]].concat(),
    ];
    for args in &tries {
        let said = refused(&h, args);
        assert!(
            said.contains("refused: names a client in "),
            "{args:?}: {said}"
        );
        assert!(!said.to_lowercase().contains("zorblat"), "{args:?}: {said}");
    }
    // Refused for their form, before any list is asked.
    for args in [
        [
            &["await"][..],
            on,
            &["--room", "Zorblat", "--author", "noor"],
        ]
        .concat(),
        [&["done"][..], on, &["--evidence", "Zorblat"]].concat(),
        [
            &["block"][..],
            on,
            &["--class", "tooling_ci", "--by", "red"],
            &["--follow-up", "2099-01-01T08:00:00Z"],
            &["--follow-up-room", "Zorblat"],
        ]
        .concat(),
    ] {
        let said = refused(&h, &args);
        assert!(!said.to_lowercase().contains("zorblat"), "{args:?}: {said}");
    }
    assert_eq!(nodes(&h), 1);
    assert_eq!(version(&h, &node), v);
}

#[test]
fn work_stores_nothing_while_a_name_list_cannot_be_read() {
    let h = home();
    fs::remove_file(listing(&h)).unwrap();
    let said = refused(&h, &["add", "print the menu"]);
    assert!(said.contains("refused: a list of "), "{said}");
    assert_eq!(nodes(&h), 0);
}

/// A started node of an owner whose name no list holds yet.
fn owned_before_listing(h: &Home) -> String {
    let node = step(h, "print the menu", "Zorblat");
    change(h, "start", &node, &[]);
    node
}

/// Blocks `node`, to ask again at `SOON` in a room the guard file does not name.
fn block_in_review(h: &Home, node: &str) -> String {
    let v = version(h, node);
    let mut args = vec!["block", node, "--version", &v];
    args.extend(["--class", "tooling_access", "--by", "no printer"]);
    args.extend(["--follow-up", SOON, "--follow-up-room", "review"]);
    let out = run_at(h, ME, NOW, &args);
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stderr).unwrap()
}

#[test]
fn a_follow_up_naming_a_name_listed_since_is_not_held() {
    let h = home();
    let node = owned_before_listing(&h);
    listing(&h);
    let said = block_in_review(&h, &node);
    assert!(
        said.contains("follow-up not scheduled: refused: names a client in "),
        "{said}"
    );
    assert!(!said.to_lowercase().contains("zorblat"), "{said}");
    assert_eq!(held(&h), 0);
}

#[test]
fn a_held_follow_up_naming_a_name_listed_since_is_not_posted() {
    let h = home();
    let node = owned_before_listing(&h);
    block_in_review(&h, &node);
    assert_eq!(held(&h), 1);
    listing(&h);
    let d = Daemon::start_at(
        &h,
        "2026-11-27T09:00:00Z",
        &[("BRAIN_TEST_SCHEDULED_EVERY_MS", "100")],
    );
    let refused = || d.stderr().contains("refused: names a client in ");
    until(
        "the follow-up looked at",
        || refused() || held(&h) == 0,
        || d.stderr(),
    );
    assert!(refused(), "{}", d.stderr());
    assert_eq!(held(&h), 1);
    let posted = fs::read_dir(h.vault.path().join("rooms/review")).map_or(0, |d| d.count());
    assert_eq!(posted, 0);
}
