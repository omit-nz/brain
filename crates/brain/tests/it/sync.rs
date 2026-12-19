//! Team sync as the `brain` binary runs it, built only with the `team-sync` feature.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use brain_sync::State;
use serde_json::json;
use sha2::{Digest, Sha256};

use super::Home;
use super::mcp::Mcp;

/// A set up home and the `sync.db` a computer in a team has.
fn in_a_team() -> (Home, PathBuf) {
    let h = Home::new();
    h.init();
    let db = h.home.path().join("data").join(brain_index::files::SYNC);
    State::open(&db).unwrap();
    (h, db)
}

fn hook(h: &Home, path: &Path) {
    let payload = json!({
        "tool_name": "Write",
        "tool_input": { "file_path": path },
        "tool_response": { "type": "create", "originalFile": null, "structuredPatch": [] },
    });
    h.brain()
        .args(["hook", "post-write"])
        .write_stdin(payload.to_string())
        .assert()
        .success();
}

fn marked(db: &Path, rel: &str, bytes: &[u8]) -> bool {
    let hash: [u8; 32] = Sha256::digest(bytes).into();
    State::open(db).unwrap().is_agent_write(rel, hash).unwrap()
}

#[test]
fn a_write_the_hook_saw_is_marked_as_an_agents() {
    let (h, db) = in_a_team();
    h.put("plans/a.md", "one\n");
    assert!(!marked(&db, "plans/a.md", b"one\n"));
    hook(&h, &h.vault.path().join("plans/a.md"));
    assert!(marked(&db, "plans/a.md", b"one\n"));
    assert!(!marked(&db, "plans/a.md", b"edited by hand\n"));
}

#[test]
fn a_capture_is_marked_as_an_agents() {
    let (h, db) = in_a_team();
    let out = h
        .brain()
        .args(["add", "the plan is agreed"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    // The command prints where it put the note.
    let rel = String::from_utf8(out.stdout).unwrap().trim().to_string();
    let note = h.vault.path().join(&rel);
    assert!(marked(&db, &rel, &fs::read(&note).unwrap()));
}

#[test]
fn a_computer_in_no_team_gets_no_sync_db_from_a_write() {
    let h = Home::new();
    h.init();
    h.put("a.md", "one\n");
    hook(&h, &h.vault.path().join("a.md"));
    h.brain().args(["add", "kept"]).assert().success();
    assert!(
        !h.home
            .path()
            .join("data")
            .join(brain_index::files::SYNC)
            .exists()
    );
}

#[test]
fn a_save_during_a_first_sync_is_not_held_by_the_mark() {
    let (h, db) = in_a_team();
    h.put("a.md", "one\n");
    let busy = rusqlite::Connection::open(&db).unwrap();
    busy.execute_batch("BEGIN IMMEDIATE").unwrap();
    let began = Instant::now();
    hook(&h, &h.vault.path().join("a.md"));
    // Well under the five seconds a write otherwise waits for a database.
    assert!(
        began.elapsed() < Duration::from_secs(4),
        "{:?}",
        began.elapsed()
    );
    busy.execute_batch("ROLLBACK").unwrap();
    assert!(!marked(&db, "a.md", b"one\n"));
}

#[test]
fn a_write_an_antigravity_hook_saw_is_marked_as_an_agents() {
    let (h, db) = in_a_team();
    h.put("a.md", "one\n");
    let path = h.vault.path().join("a.md");
    let payload = json!({"conversationId": "c1", "error": "",
        "toolCall": {"name": "write_to_file", "args": {"TargetFile": path}}});
    h.brain()
        .args(["hook", "--door", "antigravity", "post-write"])
        .write_stdin(payload.to_string())
        .assert()
        .success();
    assert!(marked(&db, "a.md", b"one\n"));
}

#[test]
fn a_capture_and_a_correction_over_mcp_are_marked_as_an_agents() {
    let (h, db) = in_a_team();
    h.put("plan.md", "---\ntitle: Plan\n---\nmonday\n");
    h.brain().args(["index"]).assert().success();
    let mut server = Mcp::start_with(&h, &[]);
    // The reply names the note it wrote as `path="..."`.
    let mut saved = |tool: &str, args| {
        let (text, err) = server.text(tool, args);
        assert!(!err, "{text}");
        text.split("path=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap()
            .to_string()
    };
    let first = saved("capture", json!({"text": "the plan is agreed"}));
    assert!(marked(
        &db,
        &first,
        &fs::read(h.vault.path().join(&first)).unwrap()
    ));
    let second = saved(
        "correct",
        json!({"target": "plan.md", "correction": "tuesday"}),
    );
    assert!(marked(
        &db,
        &second,
        &fs::read(h.vault.path().join(&second)).unwrap()
    ));
}

#[test]
fn a_correction_at_a_terminal_is_marked_as_an_agents() {
    let (h, db) = in_a_team();
    h.put("plan.md", "---\ntitle: Plan\n---\nmonday\n");
    h.brain().args(["index"]).assert().success();
    let out = h
        .brain()
        .args(["correct", "plan.md", "tuesday"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let rel = String::from_utf8(out.stdout).unwrap().trim().to_string();
    let note = fs::read(h.vault.path().join(&rel)).unwrap();
    assert!(marked(&db, &rel, &note));
}
