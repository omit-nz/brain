//! Script plugins through the binary: the window that turns one on.

#![cfg(unix)]

use std::fs;

use brain_platform::fs::Lock;

use brain_index::store::Store;
use brain_platform::clock::{Clock, SystemClock};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::Home;
use crate::daemon::{Daemon, until};
use crate::mcp::Mcp;
use crate::share::{asking, held_window, two, window};

const MANIFEST: &str = "api = 1\nname = \"follow-ups\"\nreads = [\"work\"]\nwork = [\"add\"]\n";
const SCRIPT: &str = "export function run() {}\n";

fn install(h: &Home) {
    let folder = h.home.path().join("data/plugins/follow-ups");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("plugin.toml"), MANIFEST).unwrap();
    fs::write(folder.join("main.js"), SCRIPT).unwrap();
}

fn hash() -> String {
    let mut hash = Sha256::new();
    for part in [MANIFEST, SCRIPT] {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part);
    }
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Leaves the request a person's tool leaves, for the files as `install` writes them.
fn leave(h: &Home) {
    let vault = h.vault.path().canonicalize().unwrap();
    let request =
        json!({"vault": vault, "name": "follow-ups", "hash": hash(), "at": SystemClock.now()});
    let requests = h.home.path().join("data/requests");
    fs::create_dir_all(&requests).unwrap();
    fs::write(requests.join("tmp"), request.to_string()).unwrap();
    fs::rename(requests.join("tmp"), requests.join("plugin.json")).unwrap();
}

fn meta(h: &Home, key: &str) -> String {
    Store::open(&h.home.path().join("data"))
        .ok()
        .and_then(|s| s.meta(key).unwrap())
        .unwrap_or_default()
}

fn wait_result(h: &Home, d: &Daemon, outcome: &str) {
    until(
        &format!("a window answered {outcome}"),
        || meta(h, "plugin.result").starts_with(outcome),
        || d.stderr(),
    );
}

fn yes(h: &Home) -> String {
    meta(h, "plugin.approved.follow-ups")
}

#[test]
fn a_yes_turns_a_plugin_on() {
    let h = two();
    install(&h);
    let d = asking(&h, &window(&h, "exit 0"), &[]);
    leave(&h);
    until("the yes kept", || !yes(&h).is_empty(), || d.stderr());
    assert!(yes(&h).ends_with(&format!(" {}", hash())), "{}", yes(&h));
    assert!(meta(&h, "plugin.result").starts_with("yes"));
    let said = fs::read_to_string(h.home.path().join("shown")).unwrap();
    assert!(
        said.starts_with("run|Turn on the plugin \"follow-ups\"?|"),
        "{said}"
    );
    assert!(
        said.contains("the notes in \"work\" and add steps to your work list"),
        "{said}"
    );
    assert!(said.trim_end().ends_with("|Turn on"), "{said}");
}

#[test]
fn a_no_leaves_it_off() {
    let h = two();
    install(&h);
    let d = asking(&h, &window(&h, "exit 1"), &[]);
    leave(&h);
    wait_result(&h, &d, "no");
    assert_eq!(yes(&h), "");
}

#[test]
fn a_yes_to_files_changed_while_the_window_was_open_holds_nothing() {
    let h = two();
    install(&h);
    let (gate, stub) = held_window(&h);
    let d = asking(&h, &stub, &[]);
    leave(&h);
    until(
        "the window open",
        || h.home.path().join("shown").exists(),
        || d.stderr(),
    );
    fs::write(
        h.home.path().join("data/plugins/follow-ups/main.js"),
        "export function run() { 1 }\n",
    )
    .unwrap();
    fs::write(gate, "").unwrap();
    wait_result(
        &h,
        &d,
        "failed: the plugin changed while the window was open",
    );
    assert_eq!(yes(&h), "");
}

/// The example: a line someone promised in a meeting note becomes a step. The guide prints it.
const FOLLOW_UPS: &str = include_str!("fixtures/follow-ups/main.js");
const FOLLOW_UPS_MANIFEST: &str = include_str!("fixtures/follow-ups/plugin.toml");

/// A home with one meeting note, indexed, and the plugin `script` installed and said yes to.
fn granted(script: &str) -> Home {
    let h = two();
    h.put("meetings/a.md", "I will send it\nother\n");
    h.run(&["index"]);
    let folder = h.home.path().join("data/plugins/follow-ups");
    fs::create_dir_all(&folder).unwrap();
    let manifest = MANIFEST.replace("[\"work\"]", "[\"meetings\"]");
    fs::write(folder.join("plugin.toml"), &manifest).unwrap();
    fs::write(folder.join("main.js"), script).unwrap();
    let mut hash = Sha256::new();
    for part in [manifest.as_str(), script] {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part);
    }
    let hash: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    let id: String = rusqlite::Connection::open(h.store_db())
        .unwrap()
        .query_row("SELECT id FROM vaults", [], |r| r.get(0))
        .unwrap();
    Store::open(&h.home.path().join("data"))
        .unwrap()
        .set_meta("plugin.approved.follow-ups", &format!("{id} {hash}"))
        .unwrap();
    h
}

fn run_with(h: &Home, env: &[(&str, &str)]) -> (String, bool) {
    Mcp::start_with(h, env).text("plugin_run", json!({"name": "follow-ups"}))
}

fn run(h: &Home) -> (String, bool) {
    run_with(h, &[])
}

fn open_steps(h: &Home) -> String {
    h.run(&["work", "open", "--all"])
}

#[test]
fn the_follow_ups_example_adds_a_step() {
    let h = granted(FOLLOW_UPS);
    let (said, err) = run(&h);
    assert!(!err, "{said}");
    assert!(said.contains(r#""added":["I will send it"]"#), "{said}");
    assert!(open_steps(&h).contains("I will send it"));
}

#[test]
fn a_run_adds_to_brain_db_and_makes_no_work_db() {
    let h = granted(FOLLOW_UPS);
    let (said, err) = run(&h);
    assert!(!err, "{said}");
    let nodes: i64 = rusqlite::Connection::open(h.store_db())
        .unwrap()
        .query_row("SELECT count(*) FROM work_nodes", [], |r| r.get(0))
        .unwrap();
    assert_eq!(nodes, 1);
    assert!(!h.home.path().join("data/work.db").exists());
}

#[test]
fn a_second_run_over_a_changed_note_adds_only_the_new_line() {
    let h = granted(FOLLOW_UPS);
    run(&h);
    let (said, _) = run(&h);
    assert!(said.contains(r#""read":0,"added":[]"#), "{said}");
    h.put("meetings/a.md", "I will send it\nI will call them\n");
    h.run(&["index"]);
    let (said, _) = run(&h);
    assert!(said.contains(r#""added":["I will call them"]"#), "{said}");
    // The state file lost: the ids still keep a step from being added twice.
    fs::remove_file(h.home.path().join("data/plugins/follow-ups/state.json")).unwrap();
    let (said, err) = run(&h);
    assert!(!err, "{said}");
    assert!(said.contains(r#""added":[]"#), "{said}");
}

#[test]
fn a_run_that_fails_reads_its_notes_again() {
    let h = granted(
        r#"export async function run(brain) {
  const notes = await brain.newNotes("meetings");
  await brain.work.add({ title: "promised", ref: "one" });
  if (notes.length) throw new Error("half way");
}
"#,
    );
    for _ in 0..2 {
        let (said, err) = run(&h);
        assert!(err && said.contains("half way"), "{said}");
    }
    let open = open_steps(&h);
    assert_eq!(open.matches("promised").count(), 1, "{open}");
}

#[test]
fn a_run_without_a_yes_does_nothing() {
    let h = granted(FOLLOW_UPS);
    Store::open(&h.home.path().join("data"))
        .unwrap()
        .set_meta("plugin.approved.follow-ups", "")
        .unwrap();
    let (said, err) = run(&h);
    assert!(err && said.contains("has not said yes"), "{said}");
    assert!(!open_steps(&h).contains("I will send it"));
}

#[test]
fn a_script_stuck_in_a_built_in_call_is_killed() {
    let h = granted("export function run() { const a = []; a.length = 2 ** 28; a.join(''); }\n");
    let (said, err) = run_with(&h, &[("BRAIN_TEST_PLUGIN_DEADLINE_MS", "1500")]);
    assert!(err && said.contains("was stopped"), "{said}");
}

#[test]
fn a_broken_state_file_stops_the_run() {
    let h = granted(FOLLOW_UPS);
    fs::write(
        h.home.path().join("data/plugins/follow-ups/state.json"),
        "{",
    )
    .unwrap();
    let (said, err) = run(&h);
    assert!(err && said.contains("state.json"), "{said}");
    assert!(!open_steps(&h).contains("I will send it"));
}

#[test]
fn a_run_stops_at_its_caps() {
    let h = granted(
        r#"export async function run(brain) {
  await brain.newNotes("meetings");
  await brain.work.add({ title: "x".repeat(900), ref: "long" });
  for (let i = 0; i < 150; i++) {
    try { await brain.work.add({ title: "step " + i, ref: String(i) }); } catch (e) {}
  }
}
"#,
    );
    let (said, err) = run(&h);
    assert!(!err, "{said}");
    assert!(said.contains(&"x".repeat(500)) && !said.contains(&"x".repeat(501)));
    assert!(
        said.contains("step 98") && !said.contains("step 99"),
        "{said}"
    );
    // The refused steps leave the notes unread, and the next run adds the rest.
    let (said, _) = run(&h);
    assert!(
        said.contains(r#""read":1"#) && said.contains("step 149"),
        "{said}"
    );
}

#[test]
fn a_second_run_at_once_is_refused() {
    let h = granted(FOLLOW_UPS);
    let _held = Lock::acquire(&h.home.path().join("data/plugins/follow-ups/run.lock")).unwrap();
    let (said, err) = run(&h);
    assert!(err && said.contains("already running"), "{said}");
}

#[test]
fn a_folder_not_granted_cannot_be_read() {
    let h = granted(
        r#"export async function run(brain) { await brain.newNotes("work"); }
"#,
    );
    let (said, err) = run(&h);
    assert!(err && said.contains("was not given the folder"), "{said}");
}

#[test]
fn work_left_queued_is_done_before_the_notes_are_marked_read() {
    let h = granted(
        r#"export function run(brain) {
  brain.newNotes("meetings").then(async (notes) => {
    for (const title of ["first", "second"]) await brain.work.add({ title, ref: title });
  });
}
"#,
    );
    let (said, err) = run(&h);
    assert!(!err, "{said}");
    assert!(said.contains(r#""added":["first","second"]"#), "{said}");
}

#[test]
fn a_failure_in_work_nobody_awaited_fails_the_run() {
    let h = granted(
        r#"export async function run(brain) {
  brain.newNotes("meetings").then(() => { throw new Error("half way"); });
}
"#,
    );
    // Twice: the notes stay unread, so the next run meets the same failure.
    for _ in 0..2 {
        let (said, err) = run(&h);
        assert!(err && said.contains("half way"), "{said}");
    }
}

#[test]
fn a_failure_the_script_catches_does_not_fail_the_run() {
    let h = granted(
        r#"export async function run(brain) {
  await brain.newNotes("meetings");
  const late = Promise.reject(new Error("expected"));
  await null;
  await late.catch(() => {});
}
"#,
    );
    let (said, err) = run(&h);
    assert!(!err && said.contains(r#""read":1"#), "{said}");
}

#[test]
fn a_note_asked_for_twice_is_counted_once() {
    let h = granted(
        r#"export async function run(brain) {
  await brain.newNotes("meetings");
  await brain.newNotes("meetings/");
}
"#,
    );
    let (said, err) = run(&h);
    assert!(!err && said.contains(r#""read":1,"#), "{said}");
}

#[test]
fn a_step_with_no_title_is_refused() {
    let h = granted(
        r#"export async function run(brain) { await brain.work.add({ ref: "one" }); }
"#,
    );
    let (said, err) = run(&h);
    assert!(err && said.contains("has a title"), "{said}");
    assert!(!open_steps(&h).contains("undefined"));
}

#[test]
fn the_guide_example_is_the_fixture() {
    let guide = include_str!("../../../../docs/plugins.md");
    assert!(guide.contains(&format!("```toml\n{FOLLOW_UPS_MANIFEST}```")));
    assert!(guide.contains(&format!("```js\n{FOLLOW_UPS}```")));
}

/// macOS only: asking opens a window.
#[cfg(target_os = "macos")]
#[test]
fn the_example_works_end_to_end_over_mcp() {
    let h = two();
    h.put("meetings/a.md", "I will send it\nother\n");
    h.run(&["index"]);
    let folder = h.home.path().join("data/plugins/follow-ups");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("plugin.toml"), FOLLOW_UPS_MANIFEST).unwrap();
    fs::write(folder.join("main.js"), FOLLOW_UPS).unwrap();
    let d = asking(&h, &window(&h, "exit 0"), &[]);
    let mut m = Mcp::start(&h);
    let (said, err) = m.text("plugins", json!({}));
    assert!(!err && said.contains("follow-ups: off"), "{said}");
    assert!(said.contains("# Script plugins"), "{said}");
    let name = json!({"name": "follow-ups"});
    let (said, err) = m.text("plugin_turn_on", name.clone());
    assert!(!err && said.contains("window on their screen"), "{said}");
    until("the yes kept", || !yes(&h).is_empty(), || d.stderr());
    let (said, _) = m.text("plugins", json!({}));
    assert!(said.contains("follow-ups: on"), "{said}");
    assert!(said.contains("The last window: yes"), "{said}");
    let (said, err) = m.text("plugin_run", name.clone());
    assert!(
        !err && said.contains(r#""added":["I will send it"]"#),
        "{said}"
    );
    let (said, err) = m.text("plugin_remove", name.clone());
    assert!(!err, "{said}");
    assert_eq!(yes(&h), "");
    let (said, _) = m.text("plugins", json!({}));
    assert!(said.contains("None is installed"), "{said}");
    let (said, err) = m.text("plugin_run", name);
    assert!(err && said.contains("no plugin named"), "{said}");
}

#[test]
fn a_plugin_that_cannot_load_says_why_in_the_list() {
    let h = granted(FOLLOW_UPS);
    fs::write(
        h.home.path().join("data/plugins/follow-ups/plugin.toml"),
        format!("{FOLLOW_UPS_MANIFEST}ask = \"x\"\n"),
    )
    .unwrap();
    let (said, err) = Mcp::start(&h).text("plugins", json!({}));
    assert!(
        !err && said.contains("follow-ups: cannot be used") && said.contains("ask"),
        "{said}"
    );
}
