//! What brain keeps of each tool call an AI makes: what was asked and what came back, never the
//! words of a note.

use std::fs;
use std::time::{Duration, Instant};

use brain_platform::clock::{Clock, SystemClock};
use brain_reflex::TRACES;
use brain_reflex::trace::{Run, Store};
use serde_json::{Value, json};

use super::Home;
use super::mcp::{Mcp, indexed};

const ID: &str = "0195f2e0-0000-7000-8000-000000000001";

/// One note of riley's, due, whose body and title appear in no question asked of it.
fn one_note() -> Home {
    indexed(&[(
        "plan.md",
        &format!(
            "---\nid: {ID}\ntitle: Perihelion plan\nowner: riley\nreview: 2020-01-01\n---\nzanzibar \
             quokka waters the orchard\n"
        ),
    )])
}

fn calls(h: &Home) -> Vec<Value> {
    h.json(&["calls", "--json"]).as_array().unwrap().clone()
}

/// The calls, once `n` have been written whole. A record is written after its reply, and a server
/// hung up on waits for its queue only so long, so a slow runner's last records are read with the
/// server still up. A call is listed as soon as its row is made, before its reply is filled in.
pub(crate) fn written(h: &Home, n: usize) -> Vec<Value> {
    wait(h, n, true)
}

/// The calls, once `n` rows are made, whether or not their replies are filled in.
fn begun(h: &Home, n: usize) -> Vec<Value> {
    wait(h, n, false)
}

fn wait(h: &Home, n: usize, whole: bool) -> Vec<Value> {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        let held = calls(h);
        let ready = held
            .iter()
            .filter(|c| !whole || !c["reply_bytes"].is_null())
            .count();
        if ready >= n {
            return held;
        }
        assert!(Instant::now() < until, "{ready} of {n} calls written");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The server's stderr once it says `n` calls were not traced, or as it stands ten seconds after
/// `asked`, and how long after `asked` that was. Stderr is written a piece at a time, so only a line
/// that has ended is counted: before that, the reason may not be there yet.
fn untraced(h: &Home, n: usize, asked: Instant) -> (String, Duration) {
    let err = h.home.path().join("mcp.err");
    let said = loop {
        let said = fs::read_to_string(&err).unwrap_or_default();
        let whole = said
            .split_inclusive('\n')
            .filter(|l| l.contains("not traced") && l.ends_with('\n'))
            .count();
        if whole >= n || asked.elapsed() > Duration::from_secs(10) {
            break said;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    (said, asked.elapsed())
}

/// The trace files' bytes, the log beside them included.
fn kept(h: &Home) -> String {
    let mut bytes = Vec::new();
    for entry in fs::read_dir(h.home.path().join("data")).unwrap() {
        let path = entry.unwrap().path();
        if path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with(TRACES)
        {
            bytes.extend(fs::read(path).unwrap_or_default());
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn db(h: &Home) -> rusqlite::Connection {
    rusqlite::Connection::open(h.home.path().join("data").join(TRACES)).unwrap()
}

#[test]
fn a_call_is_recorded_with_what_was_asked_and_what_came_back() {
    let h = one_note();
    let mut m = Mcp::start(&h);
    let asked = json!({"query": "orchard", "limit": 3});
    let (text, err) = m.text("search_my_brain", asked.clone());
    assert!(!err && text.contains(ID), "{text}");
    let (due, _) = m.text("due", json!({"within_days": 7}));
    let held = written(&h, 2);
    assert_eq!(held.len(), 2, "{held:?}");
    // Newest first.
    assert_eq!(held[0]["tool"], "due");
    assert_eq!(held[0]["args"], json!({"within_days": 7}));
    assert_eq!(held[0]["reply_bytes"], due.len());
    assert_eq!(held[0]["notes"], json!([ID]));
    assert_eq!(held[1]["tool"], "search_my_brain");
    assert_eq!(held[1]["args"], asked);
    assert_eq!(held[1]["reply_bytes"], text.len());
    assert_eq!(held[1]["notes"], json!([ID]));
    for call in &held {
        assert_eq!(call["door"], "claude_code", "{call}");
        assert_eq!(call["error"], false, "{call}");
        let at: jiff::Timestamp = call["at"].as_str().unwrap().parse().unwrap();
        let ago = SystemClock.now().duration_since(at).as_secs();
        assert!((0..600).contains(&ago), "{call}");
    }
}

#[test]
fn no_note_text_is_kept() {
    let h = one_note();
    h.share_all();
    let mut m = Mcp::start(&h);
    let ok = |m: &mut Mcp, tool: &str, args: Value| {
        let (text, err) = m.text(tool, args);
        assert!(!err, "{tool}: {text}");
        text
    };
    ok(&mut m, "search_my_brain", json!({"query": "orchard"}));
    let company = ok(&mut m, "search_company", json!({"query": "orchard"}));
    assert!(company.contains("waters the orchard"), "{company}");
    ok(&mut m, "due", json!({}));
    ok(
        &mut m,
        "capture",
        json!({"text": "obsidian wombat", "title": "marmalade heron", "kind": "rule"}),
    );
    ok(
        &mut m,
        "correct",
        json!({"target": "plan.md", "correction": "turquoise badger"}),
    );
    ok(
        &mut m,
        "room_post",
        json!({"text": "saffron lynx", "title": "cobalt newt", "as": "tester"}),
    );
    let read = ok(&mut m, "room_new", json!({"as": "other"}));
    assert!(read.contains("saffron lynx"), "{read}");
    ok(&mut m, "room_list", json!({}));
    ok(
        &mut m,
        "report_miss",
        json!({"query": "amber vole", "kind": "wrong", "expected": "teal", "truth": "umber",
               "source": "plan.md", "shown": "plan.md"}),
    );
    let file = std::fs::read_dir(h.vault.path().join("rooms/squads"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .file_name();
    let posted = format!("rooms/squads/{}", file.to_str().unwrap());
    ok(
        &mut m,
        "report_slip",
        json!({"room": "squads", "post": posted, "owes": "ana", "what": "never seen"}),
    );
    let held = written(&h, 10);
    drop(m);
    assert_eq!(held.len(), 10, "{held:?}");
    let of = |tool: &str| held.iter().find(|c| c["tool"] == tool).unwrap();
    assert_eq!(
        of("capture")["args"],
        json!({"text": "15 characters", "title": "15 characters", "kind": "rule"})
    );
    assert_eq!(
        of("correct")["args"],
        json!({"target": "7 characters", "correction": "16 characters"})
    );
    assert_eq!(
        of("report_miss")["args"],
        json!({"query": "10 characters", "kind": "wrong", "expected": "4 characters",
               "truth": "5 characters", "source": "7 characters", "shown": "7 characters"})
    );
    assert_eq!(
        of("report_slip")["args"],
        json!({"room": "squads", "post": format!("{} characters", posted.len()),
               "owes": "ana", "what": "10 characters"})
    );
    assert_eq!(
        of("room_post")["args"],
        json!({"room": null, "text": "12 characters", "title": "11 characters", "as": "tester"})
    );
    // The post another session read is named, so retracting it takes the call too.
    assert_eq!(of("room_new")["notes"].as_array().unwrap().len(), 1);
    let kept = kept(&h);
    assert!(kept.contains("search_my_brain"), "nothing was recorded");
    for words in [
        "zanzibar",
        "Perihelion",
        "obsidian wombat",
        "marmalade",
        "turquoise",
        "saffron",
        "cobalt",
    ] {
        assert!(!kept.contains(words), "{words} was kept");
    }
}

#[test]
fn a_question_too_long_to_be_one_is_kept_as_its_length() {
    let h = one_note();
    let mut m = Mcp::start(&h);
    let (text, err) = m.text("search_my_brain", json!({"query": "x".repeat(2_001)}));
    assert!(err, "{text}");
    let held = written(&h, 1);
    drop(m);
    assert_eq!(
        held[0]["args"],
        json!({"query": "2001 characters", "limit": null})
    );
    assert_eq!(held[0]["error"], true);
    assert_eq!(held[0]["reply_bytes"], text.len());
}

#[test]
fn a_removed_note_takes_the_calls_that_named_it() {
    let h = one_note();
    let mut m = Mcp::start(&h);
    m.text("search_my_brain", json!({"query": "orchard"}));
    m.text("room_list", json!({}));
    written(&h, 2);
    drop(m);
    fs::remove_file(h.vault.path().join("plan.md")).unwrap();
    // Gone on the second pass running (spec, "two passes running").
    h.run(&["index"]);
    h.run(&["index"]);
    let held = calls(&h);
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(held[0]["tool"], "room_list");
}

#[test]
fn a_call_is_dropped_after_30_days() {
    let h = one_note();
    let mut m = Mcp::start(&h);
    m.text("room_list", json!({}));
    written(&h, 1);
    drop(m);
    let aged = "UPDATE runs SET started_ns = started_ns - ?1";
    let day = 24 * 60 * 60 * 1_000_000_000_i64;
    db(&h).execute(aged, [29 * day]).unwrap();
    assert_eq!(calls(&h).len(), 1);
    db(&h).execute(aged, [2 * day]).unwrap();
    assert_eq!(h.run(&["calls"]), "no calls recorded\n");
}

#[test]
fn the_command_prints_the_last_calls_newest_first() {
    let h = one_note();
    let mut m = Mcp::start(&h);
    m.text("room_list", json!({}));
    m.text("search_my_brain", json!({"query": "orchard"}));
    let (due, _) = m.text("due", json!({"within_days": 7}));
    written(&h, 3);
    drop(m);
    // Runs that are no tool call are not calls.
    let store = Store::open(&h.home.path().join("data").join(TRACES)).unwrap();
    Run::record(&store, "memory follow").finish().unwrap();
    let said = h.run(&["calls", "--last", "2"]);
    let lines: Vec<&str> = said.lines().collect();
    assert_eq!(lines.len(), 2, "{said}");
    assert!(
        lines[0].ends_with(&format!(
            "claude_code  due  {{\"within_days\":7}}  {} bytes, 1 note",
            due.len()
        )),
        "{said}"
    );
    assert!(lines[1].contains("search_my_brain"), "{said}");
    assert_eq!(h.run(&["calls"]).lines().count(), 3);
}

#[test]
fn nothing_recorded_makes_no_trace_file() {
    let h = one_note();
    assert_eq!(h.run(&["calls"]), "no calls recorded\n");
    assert!(!h.home.path().join("data").join(TRACES).exists());
}

/// Another writer holding the file is waited on for five seconds; a reply is not.
#[test]
fn a_busy_trace_store_never_holds_a_reply() {
    let h = one_note();
    let mut m = Mcp::start(&h);
    m.text("room_list", json!({}));
    let held = db(&h);
    held.execute_batch("BEGIN IMMEDIATE").unwrap();
    let asked = Instant::now();
    let (text, err) = m.text("room_list", json!({}));
    assert!(!err, "{text}");
    assert!(
        asked.elapsed() < Duration::from_millis(3_500),
        "{:?}",
        asked.elapsed()
    );
}

/// A store held past the five seconds a record waits on it is tried again, so the call is still
/// recorded once it is free.
#[test]
fn a_store_busy_past_its_wait_still_records_the_call() {
    let h = one_note();
    let mut m = Mcp::start(&h);
    m.text("room_list", json!({}));
    // Held only once brain has made it and let it go: a slow runner writes this record after its
    // reply.
    written(&h, 1);
    let held = db(&h);
    held.execute_batch("BEGIN IMMEDIATE").unwrap();
    let asked = Instant::now();
    m.text("due", json!({}));
    // Six seconds: past the five the store's first open waits, so that open fails and only a try
    // again can record the call, and well inside the four seconds tried again after it, each try
    // waiting its own five. A slow runner that starts the first open late lets it see the store
    // free and pass without the retry, which is a pass, never a false red.
    std::thread::sleep(Duration::from_secs(6).saturating_sub(asked.elapsed()));
    held.execute_batch("COMMIT").unwrap();
    // The exit waits for the record still being tried.
    drop(m);
    let listed = calls(&h);
    assert_eq!(listed.len(), 2, "{listed:?}");
    assert_eq!(listed[0]["tool"], "due", "{listed:?}");
}

/// A reply does not wait for a slow record, so each record must still follow the one before it.
#[test]
fn records_written_late_keep_the_order_of_their_calls() {
    let h = one_note();
    let mut m = Mcp::start(&h);
    m.text("room_list", json!({}));
    // Brain makes the store, not this test: a slow runner writes this record after its reply.
    written(&h, 1);
    let held = db(&h);
    held.execute_batch("BEGIN IMMEDIATE").unwrap();
    for days in [1, 2, 3] {
        m.text("due", json!({"within_days": days}));
    }
    held.execute_batch("COMMIT").unwrap();
    drop(m);
    let listed: Vec<u64> = calls(&h)
        .iter()
        .filter_map(|c| c["args"]["within_days"].as_u64())
        .collect();
    // A slow runner can drop a record: the oldest past the store's own wait, or the newest past
    // the bounded wait at exit. Those written are what is asked: in order, none from between.
    assert!(!listed.is_empty(), "{listed:?}");
    assert!(
        [3, 2, 1]
            .windows(listed.len())
            .any(|w| w == listed.as_slice()),
        "{listed:?}"
    );
}

/// A client that quits waits on brain for one bounded time, however many records a locked store
/// has left queued, and is told how many were not written.
#[test]
fn a_locked_store_holds_the_exit_once_not_once_per_record() {
    let h = one_note();
    let mut m = Mcp::start(&h);
    m.text("room_list", json!({}));
    // Brain makes the store, not this test: a slow runner writes this record after its reply.
    written(&h, 1);
    let held = db(&h);
    held.execute_batch("BEGIN IMMEDIATE").unwrap();
    for _ in 0..4 {
        m.text("room_list", json!({}));
    }
    // Each queued record waits five seconds for the store: one after another, past fifteen.
    let took = m.time_to_exit();
    assert!(took < Duration::from_secs(11), "{took:?}");
    let said = fs::read_to_string(h.home.path().join("mcp.err")).unwrap();
    assert!(said.contains("call records not written: 4"), "{said}");
}

/// A record that failed is as unwritten as one never reached.
#[test]
fn a_record_that_failed_is_counted_at_exit() {
    let h = one_note();
    fs::create_dir_all(h.home.path().join("data").join(TRACES)).unwrap();
    let mut m = Mcp::start(&h);
    m.text("room_list", json!({}));
    m.time_to_exit();
    let said = fs::read_to_string(h.home.path().join("mcp.err")).unwrap();
    assert!(said.contains("call records not written: 1"), "{said}");
}

/// A captured note's file is named from its own words, so a path is words of a note too.
#[test]
fn a_corrected_note_is_kept_as_a_source_and_never_by_name() {
    let h = one_note();
    let mut m = Mcp::start(&h);
    let (said, _) = m.text("capture", json!({"text": "obsidian wombat owes marmalade"}));
    let path = said
        .split("path=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    assert!(path.contains("obsidian-wombat"), "{said}");
    h.run(&["index"]);
    let (said, err) = m.text("correct", json!({"target": path, "correction": "no"}));
    assert!(!err, "{said}");
    let held = written(&h, 2);
    drop(m);
    assert_eq!(
        held[0]["args"]["target"],
        format!("{} characters", path.len())
    );
    // The correction and the note it corrects.
    assert_eq!(held[0]["notes"].as_array().unwrap().len(), 2, "{held:?}");
    h.run(&["index"]);
    fs::remove_file(h.vault.path().join(path)).unwrap();
    // Gone on the second pass running (spec, "two passes running").
    h.run(&["index"]);
    h.run(&["index"]);
    assert_eq!(calls(&h), Vec::<Value>::new(), "both calls named it");
}

/// A row whose reply was never written still says which notes it must go with.
#[test]
fn a_calls_notes_are_written_with_it() {
    let h = one_note();
    let mut m = Mcp::start(&h);
    m.text("room_list", json!({}));
    // Brain makes the store, not this test: a slow runner writes this record after its reply.
    written(&h, 1);
    db(&h)
        .execute_batch(
            "CREATE TRIGGER no_end BEFORE UPDATE ON spans BEGIN SELECT RAISE(ABORT, 'x'); END",
        )
        .unwrap();
    m.text("search_my_brain", json!({"query": "orchard"}));
    // The trigger keeps the second reply from being filled in.
    let held = begun(&h, 2);
    drop(m);
    assert_eq!(held[0]["notes"], json!([ID]));
}

#[test]
fn a_client_that_quits_after_the_reply_still_leaves_the_call() {
    let h = one_note();
    let mut m = Mcp::start(&h);
    m.text("room_list", json!({}));
    // Brain makes the store, not this test: a slow runner writes this record after its reply.
    written(&h, 1);
    let held = db(&h);
    held.execute_batch("BEGIN IMMEDIATE").unwrap();
    m.text("room_list", json!({}));
    m.hang_up();
    // Long enough for a server that does not wait for its record to be gone.
    std::thread::sleep(Duration::from_millis(500));
    held.execute_batch("COMMIT").unwrap();
    m.exited();
    assert_eq!(calls(&h).len(), 2);
}

#[test]
fn a_question_of_2000_characters_is_kept_as_asked() {
    let h = one_note();
    let query = "x".repeat(2_000);
    let mut m = Mcp::start(&h);
    m.text("search_my_brain", json!({"query": query}));
    let held = written(&h, 1);
    drop(m);
    assert_eq!(held[0]["args"]["query"], query);
}

#[test]
fn a_failed_call_and_two_notes_print_as_such() {
    let h = indexed(&[
        (
            "a.md",
            "---\nid: 0195f2e0-0000-7000-8000-00000000000a\nowner: riley\nreview: 2020-01-01\n---\nx\n",
        ),
        (
            "b.md",
            "---\nid: 0195f2e0-0000-7000-8000-00000000000b\nowner: riley\nreview: 2020-01-01\n---\ny\n",
        ),
    ]);
    let mut m = Mcp::start(&h);
    m.text("due", json!({}));
    let (_, err) = m.text("correct", json!({"target": "no.md", "correction": "x"}));
    assert!(err);
    written(&h, 2);
    drop(m);
    let said = h.run(&["calls"]);
    let lines: Vec<&str> = said.lines().collect();
    assert!(lines[0].ends_with("bytes, 0 notes, error"), "{said}");
    assert!(lines[1].ends_with("bytes, 2 notes"), "{said}");
}

#[test]
fn a_trace_store_that_cannot_be_written_leaves_the_reply_alone() {
    let h = one_note();
    fs::create_dir_all(h.home.path().join("data").join(TRACES)).unwrap();
    let (text, err) = Mcp::start(&h).text("room_list", json!({}));
    assert!(!err && text.starts_with("No rooms yet"), "{text}");
    let said = fs::read_to_string(h.home.path().join("mcp.err")).unwrap();
    assert!(said.contains("not traced"), "{said}");
}

/// A store that stays shut is tried for four seconds once, not for every call: when the first
/// record has given up, the next gets one try, so its reply is not held.
#[test]
fn a_store_that_stays_shut_is_waited_on_once_not_for_every_call() {
    let h = one_note();
    fs::create_dir_all(h.home.path().join("data")).unwrap();
    // Brain cannot make its own table over this one. It is an error not known to last, so it is
    // tried again, and it comes at once, where a busy store waits its own five seconds.
    db(&h).execute_batch("CREATE TABLE runs (x)").unwrap();
    let mut m = Mcp::start(&h);
    let asked = Instant::now();
    m.text("room_list", json!({}));
    let (said, took) = untraced(&h, 1, asked);
    assert!(said.contains("already exists"), "{said}");
    assert!(took > Duration::from_secs(3), "given up after {took:?}");
    let asked = Instant::now();
    let (text, err) = m.text("room_list", json!({}));
    assert!(!err && text.starts_with("No rooms yet"), "{text}");
    let (said, took) = untraced(&h, 2, asked);
    assert_eq!(said.matches("not traced").count(), 2, "{said}");
    // The same bound as for a link below, halfway to the four seconds a retry would take.
    assert!(took < Duration::from_secs(2), "said after {took:?}");
}

/// What waiting does not cure is said at once: a folder in the store's place, or a file that is no
/// database.
#[test]
fn a_trace_store_that_can_never_open_is_not_tried_again() {
    for folder in [true, false] {
        let h = one_note();
        let store = h.home.path().join("data").join(TRACES);
        if folder {
            fs::create_dir_all(&store).unwrap();
        } else {
            fs::create_dir_all(store.parent().unwrap()).unwrap();
            fs::write(&store, "no database ".repeat(400)).unwrap();
        }
        let mut m = Mcp::start(&h);
        let asked = Instant::now();
        let (text, err) = m.text("room_list", json!({}));
        assert!(!err && text.starts_with("No rooms yet"), "{text}");
        let (said, took) = untraced(&h, 1, asked);
        assert!(said.contains("not traced"), "{said}");
        // The same bound as for a link below.
        assert!(took < Duration::from_secs(2), "said after {took:?}: {said}");
    }
}

/// A link in the trace store's place is not tried again: waiting does not change it, so the call
/// is said as not traced at once, not after the four seconds a store that may pass is given.
#[cfg(unix)]
#[test]
fn a_trace_store_that_is_a_link_is_not_tried_again() {
    let h = one_note();
    let data = h.home.path().join("data");
    fs::create_dir_all(&data).unwrap();
    std::os::unix::fs::symlink(data.join("elsewhere.db"), data.join(TRACES)).unwrap();
    let mut m = Mcp::start(&h);
    let asked = Instant::now();
    let (text, err) = m.text("room_list", json!({}));
    assert!(!err && text.starts_with("No rooms yet"), "{text}");
    let (said, took) = untraced(&h, 1, asked);
    assert!(said.contains("is a link"), "{said}");
    // Tried again, it would be said after the four seconds of `AGAIN`; said at once, it takes one
    // failed open and a line to stderr. Two seconds sits halfway, so a slow runner has two
    // seconds of slack before a false red, and a retry two seconds before it passes.
    assert!(took < Duration::from_secs(2), "said after {took:?}");
}

/// A trace store made by a newer release is not tried again either: it stays newer, so the call is
/// said as not traced at once.
#[test]
fn a_trace_store_from_a_newer_release_is_not_tried_again() {
    let h = one_note();
    let data = h.home.path().join("data");
    fs::create_dir_all(&data).unwrap();
    db(&h).pragma_update(None, "user_version", 99).unwrap();
    let mut m = Mcp::start(&h);
    let asked = Instant::now();
    let (text, err) = m.text("room_list", json!({}));
    assert!(!err && text.starts_with("No rooms yet"), "{text}");
    let (said, took) = untraced(&h, 1, asked);
    assert!(said.contains("made by a newer release"), "{said}");
    // The same bound as for a link, halfway to the four seconds a retry would take.
    assert!(took < Duration::from_secs(2), "said after {took:?}");
}

#[test]
fn the_count_asked_for_is_of_calls() {
    let h = one_note();
    let mut m = Mcp::start(&h);
    m.text("room_list", json!({}));
    written(&h, 1);
    drop(m);
    // A run cut short before its call was written is no call.
    let store = Store::open(&h.home.path().join("data").join(TRACES)).unwrap();
    Run::record(&store, "mcp").finish().unwrap();
    assert_eq!(h.run(&["calls", "--last", "1"]).lines().count(), 1);
    assert!(h.run(&["calls", "--last", "1"]).contains("room_list"));
    h.brain().args(["calls", "--last", "0"]).assert().failure();
}

/// Words put in a name's place are no name, and a refused call has no note to be purged with.
#[test]
fn a_name_that_is_none_is_kept_as_its_length() {
    let h = one_note();
    let mut m = Mcp::start(&h);
    let report = json!({"room": "squads", "post": "none", "owes": "the otter owes money"});
    let (said, err) = m.text("report_slip", report);
    assert!(err, "{said}");
    for args in [
        json!({"room": "Ferret text of a message", "text": "t"}),
        json!({"as": "gibbon line one\ngibbon line two", "text": "t"}),
    ] {
        let (said, err) = m.text("room_post", args);
        assert!(err, "{said}");
    }
    let (said, err) = m.text("room_new", json!({"room": "Marmot words", "as": "me"}));
    assert!(err, "{said}");
    // The last record is written after its reply, as a slow runner writes them all. The store is
    // held only once brain has made it: a file the test made first takes no record.
    written(&h, 4);
    let late = db(&h);
    late.execute_batch("BEGIN IMMEDIATE").unwrap();
    // Words that would pass as a name, in a call refused for something else.
    let refused = json!({"room": "Not A Room", "as": "the stoat cannot pay", "text": "t"});
    let (said, err) = m.text("room_post", refused);
    assert!(err, "{said}");
    late.execute_batch("COMMIT").unwrap();
    let held = written(&h, 5);
    drop(m);
    assert_eq!(
        held[0]["args"],
        json!({"room": "10 characters", "as": "20 characters", "text": "1 characters", "title": null})
    );
    assert_eq!(
        held[1]["args"],
        json!({"room": "12 characters", "as": "2 characters"})
    );
    assert_eq!(held[3]["args"]["room"], "24 characters");
    assert_eq!(held[4]["args"]["owes"], "20 characters");
    let kept = kept(&h);
    for words in ["Ferret", "gibbon", "Marmot", "stoat", "otter"] {
        assert!(!kept.contains(words), "{words} was kept");
    }
}

/// A refused call names no note, so nothing would purge the id or the words it was given.
#[test]
fn what_a_refused_post_would_replace_is_kept_as_its_length() {
    let h = one_note();
    let mut m = Mcp::start(&h);
    for replaces in [ID, "the plover owes money"] {
        let (said, err) = m.text("room_post", json!({"text": "t", "replaces": replaces}));
        assert!(err, "{said}");
    }
    let held = written(&h, 2);
    drop(m);
    assert_eq!(held[0]["args"]["replaces"], "21 characters");
    assert_eq!(held[1]["args"]["replaces"], "36 characters");
    let kept = kept(&h);
    for words in [ID, "plover"] {
        assert!(!kept.contains(words), "{words} was kept");
    }
}

/// With no index brain cannot say what is archived, and reading makes none.
#[test]
fn without_an_index_the_calls_wait_for_brains_record() {
    let h = one_note();
    let mut m = Mcp::start(&h);
    m.text("room_list", json!({}));
    written(&h, 1);
    drop(m);
    let index = h.index_db();
    fs::remove_file(&index).unwrap();
    let said = h.run(&["calls"]);
    assert!(said.contains("brain needs to update its record"), "{said}");
    assert!(!index.exists());
}

/// A note `due` names only as left open is a source of that call too.
#[test]
fn a_note_listed_as_left_open_takes_its_calls_with_it() {
    let today = SystemClock.today();
    let h = indexed(&[(
        "open.md",
        &format!("---\nid: {ID}\nowner: riley\ndate: {today}\n---\n## Open\n"),
    )]);
    let mut m = Mcp::start(&h);
    m.text("due", json!({}));
    assert_eq!(written(&h, 1)[0]["notes"], json!([ID]));
    drop(m);
    fs::remove_file(h.vault.path().join("open.md")).unwrap();
    // Gone on the second pass running (spec, "two passes running").
    h.run(&["index"]);
    h.run(&["index"]);
    assert_eq!(calls(&h), Vec::<Value>::new());
}

#[test]
fn a_note_named_twice_in_one_reply_is_one_note() {
    let today = SystemClock.today();
    let h = indexed(&[(
        "open.md",
        &format!("---\nid: {ID}\nowner: riley\ndate: {today}\nreview: {today}\n---\n## Open\n"),
    )]);
    let mut m = Mcp::start(&h);
    let (said, _) = m.text("due", json!({}));
    assert_eq!(said.matches(ID).count(), 2, "{said}");
    assert_eq!(written(&h, 1)[0]["notes"], json!([ID]));
}

/// A guest's name stays in brain's people, not in the traces of a call that asked about it.
#[test]
fn a_persons_name_is_kept_as_its_length() {
    let h = one_note();
    let mut m = Mcp::start(&h);
    let (said, err) = m.text("person", json!({"name": "Quentin Marmoset"}));
    assert!(!err, "{said}");
    let (said, err) = m.text(
        "person_tell",
        json!({"name": "Quentin Marmoset", "action": "declined"}),
    );
    assert!(!err, "{said}");
    drop(m);
    let held = calls(&h);
    assert_eq!(held[0]["args"]["name"], "16 characters");
    assert_eq!(held[1]["args"]["name"], "16 characters");
    assert!(!kept(&h).contains("Marmoset"));
}

#[test]
fn a_lift_notes_name_is_kept_as_its_length() {
    let h = one_note();
    let mut m = Mcp::start(&h);
    let (said, err) = m.text(
        "person_tell",
        json!({"name": "Quentin Marmoset", "action": "granted", "scope": "ai", "note": "Quentin Marmoset said yes.md"}),
    );
    assert!(err, "{said}");
    drop(m);
    let held = calls(&h);
    assert_eq!(held[0]["args"]["action"], "granted");
    assert_eq!(held[0]["args"]["scope"], "ai");
    assert_eq!(held[0]["args"]["note"], "28 characters");
    assert!(!kept(&h).contains("Marmoset"));
}

#[test]
fn an_action_that_is_a_name_is_kept_as_its_length() {
    let h = one_note();
    let mut m = Mcp::start(&h);
    let (said, err) = m.text(
        "person_tell",
        json!({"name": "Quentin Marmoset", "action": "Quentin Marmoset"}),
    );
    assert!(err, "{said}");
    drop(m);
    let mut m = Mcp::start(&h);
    let (_, err) = m.text(
        "person_tell",
        json!({"name": "Quentin Marmoset", "action": "declined", "scope": "Quentin Marmoset"}),
    );
    assert!(err);
    drop(m);
    // Newest first.
    let held = calls(&h);
    assert_eq!(held[0]["args"]["scope"], "16 characters");
    assert_eq!(held[1]["args"]["action"], "16 characters");
    assert!(!kept(&h).contains("Marmoset"));
}
