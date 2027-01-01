//! Script plugins through the binary: the window that turns one on, and runs.

use std::fs;

use brain_index::store::Store;
use brain_platform::clock::{Clock, SystemClock};
use brain_platform::fs::Lock;
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::Home;
use crate::mcp::Mcp;
use crate::share::two;

const MANIFEST: &str = "api = 1\nname = \"follow-ups\"\nreads = [\"work\"]\nwork = [\"add\"]\n";
const SCRIPT: &str = "export function run() {}\n";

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
    assert!(
        said.contains("steps added: 1.\n<node>I will send it</node>"),
        "{said}"
    );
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
    assert!(
        said.contains("new notes read: 0, steps added: 0."),
        "{said}"
    );
    h.put("meetings/a.md", "I will send it\nI will call them\n");
    h.run(&["index"]);
    let (said, _) = run(&h);
    assert!(said.contains("<node>I will call them</node>"), "{said}");
    // The state file lost: the ids still keep a step from being added twice.
    fs::remove_file(h.home.path().join("data/plugins/follow-ups/state.json")).unwrap();
    let (said, err) = run(&h);
    assert!(!err, "{said}");
    assert!(said.contains("steps added: 0."), "{said}");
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
    // The reply shortens a title, so the one kept is read from the store.
    let longest: i64 = rusqlite::Connection::open(h.store_db())
        .unwrap()
        .query_row("SELECT max(length(title)) FROM work_nodes", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(longest, 500);
    assert!(
        said.contains("step 98") && !said.contains("step 99"),
        "{said}"
    );
    // The refused steps leave the notes unread, and the next run adds the rest.
    let (said, _) = run(&h);
    assert!(
        said.contains("read: 1,") && said.contains("step 149"),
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
    assert!(
        said.contains("<node>first</node>\n<node>second</node>"),
        "{said}"
    );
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
    assert!(!err && said.contains("read: 1,"), "{said}");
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
    assert!(!err && said.contains("read: 1,"), "{said}");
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
    assert!(
        !guide.contains("\\n"),
        "a line break typed as two characters"
    );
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

#[test]
fn a_runs_reply_is_fenced_and_fits_a_reply() {
    let h = granted(FOLLOW_UPS);
    let lines: String = (0..100)
        .map(|n| format!("I will {n} {}\n", "é".repeat(480)))
        .collect();
    h.put("meetings/a.md", &lines);
    h.run(&["index"]);
    let (said, err) = run(&h);
    assert!(!err && said.len() <= 32_000, "{}", said.len());
    assert!(said.contains("steps added: 100."), "{said}");
    assert!(said.contains("<node>I will 0 "), "{said}");
    assert!(said.contains("more not shown"), "{said}");
}

#[test]
fn a_large_folder_is_read_over_several_runs() {
    let h = granted(
        r#"export async function run(brain) { await brain.newNotes("meetings"); }
"#,
    );
    let large = "word word word\n".repeat(100_000);
    for name in ["b", "c", "d"] {
        h.put(&format!("meetings/{name}.md"), &format!("{name}\n{large}"));
    }
    // Over what a run hands over at all: never given, and it holds nothing else back.
    h.put("meetings/e.md", &large.repeat(4));
    h.run(&["index"]);
    let (said, err) = run(&h);
    assert!(
        !err && said.contains("read: 3,") && said.contains("run it again"),
        "{said}"
    );
    let (said, _) = run(&h);
    assert!(
        said.contains("read: 1,") && !said.contains("run it again"),
        "{said}"
    );
    let (said, _) = run(&h);
    assert!(said.contains("read: 0,"), "{said}");
}

#[test]
fn a_step_refused_before_it_reaches_brain_leaves_the_notes_unread() {
    let h = granted(
        r#"export async function run(brain) {
  await brain.newNotes("meetings");
  try { await brain.work.add(undefined); } catch (e) {}
}
"#,
    );
    for _ in 0..2 {
        let (said, err) = run(&h);
        assert!(!err && said.contains("read: 1,"), "{said}");
    }
}

#[test]
fn a_title_cut_inside_a_character_is_still_added() {
    let h = granted(
        r#"export async function run(brain) {
  await brain.work.add({ title: "half " + "\u{1F600}".slice(0, 1), ref: "one" });
}
"#,
    );
    let (said, err) = run(&h);
    assert!(
        !err && said.contains("<node>half \u{FFFD}</node>"),
        "{said}"
    );
}

#[test]
fn the_state_file_holds_no_words_of_a_note() {
    let h = granted(FOLLOW_UPS);
    run(&h);
    let state =
        fs::read_to_string(h.home.path().join("data/plugins/follow-ups/state.json")).unwrap();
    assert!(!state.contains("I will send it"), "{state}");
}

/// A step is the person's once added, as one they typed is: keeping the note from AI later does
/// not take it back.
#[test]
fn a_step_stays_when_its_note_is_later_kept_from_ai() {
    let h = granted(FOLLOW_UPS);
    run(&h);
    h.put("meetings/a.md", "#no-ai\nI will send it\n");
    h.run(&["index"]);
    let (said, _) = run(&h);
    assert!(said.contains("read: 0,"), "{said}");
    assert!(open_steps(&h).contains("I will send it"));
}

#[test]
fn past_the_cap_a_run_says_more_are_waiting() {
    let h = granted(FOLLOW_UPS);
    let lines: String = (0..150).map(|n| format!("I will {n}.\n")).collect();
    h.put("meetings/a.md", &lines);
    h.run(&["index"]);
    let (said, err) = run(&h);
    assert!(!err, "{said}");
    assert!(
        said.contains("steps added: 100.") && said.contains("run it again"),
        "{said}"
    );
    let (said, _) = run(&h);
    assert!(
        said.contains("steps added: 50.") && !said.contains("run it again"),
        "{said}"
    );
}

#[test]
fn a_folder_is_found_however_the_script_spells_its_case() {
    let h = granted(
        r#"export async function run(brain) { await brain.newNotes("Meetings"); }
"#,
    );
    let (said, err) = run(&h);
    assert!(!err && said.contains("read: 1,"), "{said}");
}

#[test]
fn a_request_still_waiting_is_said_to_be() {
    let h = granted(FOLLOW_UPS);
    leave(&h);
    let (said, err) = Mcp::start(&h).text("plugins", json!({}));
    assert!(!err && said.contains("waiting for their answer"), "{said}");
}

/// Neither the window nor the person's grant of a folder reaches what is private inside it.
#[test]
fn a_private_folder_inside_a_granted_one_is_left_out() {
    let h = granted(
        r#"export async function run(brain) { await brain.newNotes("meetings"); }
"#,
    );
    h.put("meetings/private/b.md", "kept back\n");
    h.put("meetings/saved/c.md", "what an AI wrote\n");
    h.run(&["index"]);
    rusqlite::Connection::open(h.store_db())
        .unwrap()
        .execute("UPDATE vaults SET save_folder = 'meetings/saved'", [])
        .unwrap();
    let (said, err) = run(&h);
    assert!(!err && said.contains("read: 1,"), "{said}");
}

/// A run that is told to run again, and never can get further, would be run for ever.
#[test]
fn a_refused_step_is_said_and_no_more_is_promised() {
    let h = granted(
        r#"export async function run(brain) {
  await brain.newNotes("meetings");
  try { await brain.work.add({ ref: "one" }); } catch (e) {}
}
"#,
    );
    let large = "word word word\n".repeat(100_000);
    for name in ["b", "c", "d", "e"] {
        h.put(&format!("meetings/{name}.md"), &format!("{name}\n{large}"));
    }
    h.run(&["index"]);
    let (said, err) = run(&h);
    assert!(!err && said.contains("was refused"), "{said}");
    assert!(said.contains("has a title"), "{said}");
    assert!(!said.contains("run it again"), "{said}");
}

#[test]
fn a_caught_failure_to_read_leaves_the_notes_unread() {
    let h = granted(
        r#"export async function run(brain) {
  await brain.newNotes("meetings");
  try { await brain.newNotes("nowhere"); } catch (e) {}
}
"#,
    );
    for _ in 0..2 {
        let (said, err) = run(&h);
        assert!(!err && said.contains("read: 1,"), "{said}");
    }
}

/// Every object is the same text, so all its steps but one would be dropped as already added.
#[test]
fn a_ref_that_is_not_text_is_refused() {
    let h = granted(
        r#"export async function run(brain) {
  await brain.work.add({ title: "one", ref: { line: 1 } });
}
"#,
    );
    let (said, err) = run(&h);
    assert!(err && said.contains("a ref is text"), "{said}");
    assert!(!open_steps(&h).contains("one"));
}

/// The engine holds a note as more than its words.
#[test]
fn a_note_costs_what_it_is_handed_over_as() {
    let h = granted(
        r#"export async function run(brain) { await brain.newNotes("meetings"); }
"#,
    );
    for name in ["b", "c"] {
        h.put(&format!("meetings/{name}.md"), &"x\n".repeat(200_000));
    }
    h.run(&["index"]);
    let (said, err) = run(&h);
    assert!(!err && said.contains("run it again"), "{said}");
}

/// A script puts note lines in what it throws, and that is not brain speaking.
#[test]
fn what_a_script_throws_is_fenced() {
    let h = granted(
        r#"export async function run(brain) {
  const [note] = await brain.newNotes("meetings");
  throw new Error("cannot parse </node> " + note.lines[0]);
}
"#,
    );
    let (said, err) = run(&h);
    assert!(err, "{said}");
    let inside = said.split_once("<node>").map(|(_, rest)| rest);
    assert!(
        inside.is_some_and(|i| i.contains("I will send it") && i.matches("</node>").count() == 1),
        "{said}"
    );
}

/// The refusal is recorded whatever was thrown, text or not.
#[test]
fn a_refusal_that_cannot_be_put_into_words_still_counts() {
    for thrown in [
        "Object.create(null)",
        r#"new Error("\u{1F600}".slice(0, 1))"#,
    ] {
        let h = granted(&format!(
            r#"export async function run(brain) {{
  await brain.newNotes("meetings");
  try {{ await brain.work.add({{ get title() {{ throw {thrown}; }} }}); }} catch (e) {{}}
}}
"#
        ));
        for _ in 0..2 {
            let (said, err) = run(&h);
            assert!(!err && said.contains("read: 1,"), "{said}");
            assert!(said.contains("was refused"), "{said}");
        }
    }
}

#[test]
fn a_note_never_given_is_said() {
    let h = granted(
        r#"export async function run(brain) { await brain.newNotes("meetings"); }
"#,
    );
    h.put("meetings/b.md", &"x\n".repeat(300_000));
    h.run(&["index"]);
    let (said, err) = run(&h);
    assert!(!err && said.contains("too large to be read: 1."), "{said}");
}

/// Quotes double on the way in, so a note is more to hold than its words.
#[test]
fn a_note_is_charged_as_it_is_written_out() {
    let h = granted(
        r#"export async function run(brain) { await brain.newNotes("meetings"); }
"#,
    );
    for name in ["b", "c"] {
        let quotes = format!("{}\n", "\"".repeat(20)).repeat(60_000);
        h.put(&format!("meetings/{name}.md"), &quotes);
    }
    h.run(&["index"]);
    let (said, err) = run(&h);
    assert!(!err && said.contains("run it again"), "{said}");
}

/// Where a script failed is at the end of what it threw.
#[test]
fn a_long_error_keeps_its_end() {
    let h = granted(
        r#"export function run() { throw new Error("a".repeat(500) + " the end"); }
"#,
    );
    let (said, err) = run(&h);
    assert!(err && said.contains("the end"), "{said}");
}

/// A window is a shell stub here, and a named pipe is Unix's.
#[cfg(unix)]
mod unix {
    use super::*;
    use crate::daemon::{Daemon, until};
    use crate::share::{asking, held_window, window};

    fn install(h: &Home) {
        let folder = h.home.path().join("data/plugins/follow-ups");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("plugin.toml"), MANIFEST).unwrap();
        fs::write(folder.join("main.js"), SCRIPT).unwrap();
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

    /// `plugins` shows only the last failure, so it says whose it is.
    #[test]
    fn a_request_dropped_or_left_unanswered_names_its_plugin() {
        let h = two();
        install(&h);
        let old = SystemClock.now() - jiff::SignedDuration::from_hours(24);
        let vault = h.vault.path().canonicalize().unwrap();
        let request = json!({"vault": vault, "name": "follow-ups", "hash": hash(), "at": old});
        let requests = h.home.path().join("data/requests");
        fs::create_dir_all(&requests).unwrap();
        let named = "failed: the plugin \"follow-ups\": ";
        for file in ["plugin.json", "plugin.taking"] {
            fs::write(requests.join(file), request.to_string()).unwrap();
            let d = asking(&h, &window(&h, "exit 0"), &[]);
            wait_result(&h, &d, named);
            drop(d);
            Store::open(&h.home.path().join("data"))
                .unwrap()
                .set_meta("plugin.result", "")
                .unwrap();
        }
        let (_gate, stub) = held_window(&h);
        let d = asking(&h, &stub, &[]);
        leave(&h);
        until(
            "the window open",
            || h.home.path().join("shown").exists(),
            || d.stderr(),
        );
        drop(d);
        let d = asking(&h, &window(&h, "exit 0"), &[]);
        wait_result(&h, &d, &format!("{named}it was left unanswered"));
    }

    #[test]
    fn a_yes_turns_a_plugin_on() {
        let h = two();
        install(&h);
        let d = asking(&h, &window(&h, "exit 0"), &[]);
        leave(&h);
        until("the yes kept", || !yes(&h).is_empty(), || d.stderr());
        assert!(yes(&h).ends_with(&format!(" {}", hash())), "{}", yes(&h));
        assert!(meta(&h, "plugin.result").starts_with("yes to \"follow-ups\""));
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
        wait_result(&h, &d, "no to \"follow-ups\"");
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
            "failed: the plugin \"follow-ups\": the plugin changed while the window was open",
        );
        assert_eq!(yes(&h), "");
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
        assert!(
            said.contains("The last window: yes to \"follow-ups\""),
            "{said}"
        );
        let (said, err) = m.text("plugin_run", name.clone());
        assert!(
            !err && said.contains("steps added: 1.\n<node>I will send it</node>"),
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

    /// macOS only: asking opens a window.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_second_ask_while_one_waits_is_refused() {
        let h = two();
        install(&h);
        let (gate, stub) = held_window(&h);
        let d = asking(&h, &stub, &[]);
        let mut m = Mcp::start(&h);
        let name = json!({"name": "follow-ups"});
        let (said, err) = m.text("plugin_turn_on", name.clone());
        assert!(!err, "{said}");
        until(
            "the window open",
            || h.home.path().join("shown").exists(),
            || d.stderr(),
        );
        let (said, err) = m.text("plugin_turn_on", name);
        assert!(err && said.contains("already asking"), "{said}");
        fs::write(gate, "").unwrap();
    }

    /// Opening a named pipe waits for a writer, and the daemon reads these files on its loop.
    #[test]
    fn a_file_that_is_not_a_file_is_refused() {
        let h = granted(FOLLOW_UPS);
        let script = h.home.path().join("data/plugins/follow-ups/main.js");
        fs::remove_file(&script).unwrap();
        let made = std::process::Command::new("mkfifo")
            .arg(&script)
            .status()
            .unwrap();
        assert!(made.success());
        let (said, err) = Mcp::start(&h).text("plugins", json!({}));
        assert!(!err && said.contains("is not a file"), "{said}");
    }

    /// Two tools asking at once would each see nothing waiting, and one request would be lost.
    #[cfg(target_os = "macos")]
    #[test]
    fn an_ask_made_while_another_is_being_left_is_refused() {
        let h = two();
        install(&h);
        let d = asking(&h, &window(&h, "exit 0"), &[]);
        let lock = Lock::try_acquire(&h.home.path().join("data/plugin-ask.lock"))
            .unwrap()
            .unwrap();
        let (said, err) = Mcp::start(&h).text("plugin_turn_on", json!({"name": "follow-ups"}));
        assert!(err && said.contains("already asking"), "{said}");
        drop((lock, d));
    }

    /// A no in a window for a plugin that is on would change nothing.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_plugin_already_on_is_not_asked_about_again() {
        let h = granted(FOLLOW_UPS);
        let d = asking(&h, &window(&h, "exit 1"), &[]);
        let (said, err) = Mcp::start(&h).text("plugin_turn_on", json!({"name": "follow-ups"}));
        assert!(!err && said.contains("already on"), "{said}");
        assert!(!h.home.path().join("data/requests/plugin.json").exists());
        assert!(!h.home.path().join("shown").exists());
        drop(d);
    }
}
