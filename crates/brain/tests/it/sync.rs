//! Which writes the `brain` binary marks as an agent's, for team sync.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use brain_sync::{State, VaultFolder};
use serde_json::json;
use sha2::{Digest, Sha256};

use super::Home;
use super::mcp::Mcp;

/// The folder `path` of the home's vault. The mark asks no row which vault it is of.
fn in_vault<'a>(h: &'a Home, path: &'a str) -> VaultFolder<'a> {
    VaultFolder {
        vault: "v",
        root: h.vault.path(),
        path: Path::new(path),
    }
}

/// A set up home and the `sync.db` a computer in a team has.
fn in_a_team() -> (Home, PathBuf) {
    let h = Home::new();
    h.init();
    let db = h.home.path().join("data").join(brain_index::files::SYNC);
    // A mark is kept only for a note sync could carry.
    let shared = h.vault.path().join("plans");
    fs::create_dir_all(&shared).unwrap();
    State::open(&db)
        .unwrap()
        .set_folder(brain_wire::Id([9; 16]), in_vault(&h, "plans"))
        .unwrap();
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
    h.put("plans/a.md", "one\n");
    let busy = rusqlite::Connection::open(&db).unwrap();
    busy.execute_batch("BEGIN IMMEDIATE").unwrap();
    let began = Instant::now();
    hook(&h, &h.vault.path().join("plans/a.md"));
    // Well under the five seconds a write otherwise waits for a database.
    assert!(
        began.elapsed() < Duration::from_secs(4),
        "{:?}",
        began.elapsed()
    );
    busy.execute_batch("ROLLBACK").unwrap();
    assert!(!marked(&db, "plans/a.md", b"one\n"));
}

#[test]
fn a_write_an_antigravity_hook_saw_is_marked_as_an_agents() {
    let (h, db) = in_a_team();
    h.put("plans/a.md", "one\n");
    let path = h.vault.path().join("plans/a.md");
    let payload = json!({"conversationId": "c1", "error": "",
        "toolCall": {"name": "write_to_file", "args": {"TargetFile": path}}});
    h.brain()
        .args(["hook", "--door", "antigravity", "post-write"])
        .write_stdin(payload.to_string())
        .assert()
        .success();
    assert!(marked(&db, "plans/a.md", b"one\n"));
}

#[test]
fn a_capture_and_a_correction_over_mcp_are_marked_as_an_agents() {
    let (h, db) = in_a_team();
    h.put("plans/plan.md", "---\ntitle: Plan\n---\nmonday\n");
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
        json!({"target": "plans/plan.md", "correction": "tuesday"}),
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
    h.put("plans/plan.md", "---\ntitle: Plan\n---\nmonday\n");
    h.brain().args(["index"]).assert().success();
    let out = h
        .brain()
        .args(["correct", "plans/plan.md", "tuesday"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let rel = String::from_utf8(out.stdout).unwrap().trim().to_string();
    let note = fs::read(h.vault.path().join(&rel)).unwrap();
    assert!(marked(&db, &rel, &note));
}

#[test]
fn a_confirm_at_a_terminal_is_marked_as_an_agents() {
    let (h, db) = in_a_team();
    h.put("plans/plan.md", "---\nowner: riley\n---\nmonday\n");
    h.brain().args(["index"]).assert().success();
    let out = h
        .brain()
        .args(["confirm", "plans/plan.md"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let note = fs::read(h.vault.path().join("plans/plan.md")).unwrap();
    assert!(String::from_utf8_lossy(&note).contains("confirmed: "));
    assert!(marked(&db, "plans/plan.md", &note));
}

#[test]
fn a_note_outside_every_synced_folder_is_not_written_down() {
    let (h, db) = in_a_team();
    h.put("private/a.md", "one\n");
    hook(&h, &h.vault.path().join("private/a.md"));
    assert!(!marked(&db, "private/a.md", b"one\n"));
}

#[test]
fn an_edit_is_marked_and_a_failed_antigravity_write_is_not() {
    let (h, db) = in_a_team();
    h.put("plans/a.md", "two\n");
    let path = h.vault.path().join("plans/a.md");
    let failed = json!({"conversationId": "c1", "error": "denied",
        "toolCall": {"name": "write_to_file", "args": {"TargetFile": path}}});
    h.brain()
        .args(["hook", "--door", "antigravity", "post-write"])
        .write_stdin(failed.to_string())
        .assert()
        .success();
    assert!(!marked(&db, "plans/a.md", b"two\n"));
    let edit = json!({"tool_name": "Edit", "tool_input": {"file_path": path},
        "tool_response": {"originalFile": "one", "structuredPatch": []}});
    h.brain()
        .args(["hook", "post-write"])
        .write_stdin(edit.to_string())
        .assert()
        .success();
    assert!(marked(&db, "plans/a.md", b"two\n"));
}

#[test]
fn what_the_hook_says_still_comes_with_a_mark_to_keep() {
    let (h, db) = in_a_team();
    let config = h.home.path().join("config/config.toml");
    let text = fs::read_to_string(&config).unwrap();
    fs::write(&config, format!("{text}\n[guards]\ndashes = true\n")).unwrap();
    let body = "one \u{2014} two\n";
    h.put("plans/a.md", body);
    let path = h.vault.path().join("plans/a.md");
    let payload = json!({"tool_name": "Write", "tool_input": {"file_path": path},
        "tool_response": {"type": "create", "originalFile": null, "structuredPatch": []}});
    let out = h
        .brain()
        .args(["hook", "post-write"])
        .write_stdin(payload.to_string())
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("The save went through"),
        "{out:?}"
    );
    assert!(marked(&db, "plans/a.md", body.as_bytes()));
}

/// The mark is no part of what the hook says, so it does not go when that does.
#[test]
fn a_write_is_marked_when_the_hook_runs_over_its_budget() {
    let (h, db) = in_a_team();
    h.put("plans/a.md", "one\n");
    let path = h.vault.path().join("plans/a.md");
    let payload = json!({"tool_name": "Write", "tool_input": {"file_path": path},
        "tool_response": {"type": "create", "originalFile": null, "structuredPatch": []}});
    let out = h
        .brain()
        .args(["hook", "post-write"])
        .env("BRAIN_TEST_HOOK_BUDGET_MS", "0")
        .write_stdin(payload.to_string())
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("ran over"), "{said}");
    assert!(marked(&db, "plans/a.md", b"one\n"));
}

#[test]
fn a_write_is_marked_when_the_hook_cannot_keep_what_it_found() {
    let (h, db) = in_a_team();
    h.put("plans/a.md", "one\n");
    let path = h.vault.path().join("plans/a.md");
    // A file where the sessions' folder goes, so nothing can be staged for the next step.
    fs::write(h.home.path().join("data").join("push"), "").unwrap();
    let payload = json!({"conversationId": "c1", "error": "",
        "toolCall": {"name": "write_to_file", "args": {"TargetFile": path}}});
    let out = h
        .brain()
        .args(["hook", "--door", "antigravity", "post-write"])
        .write_stdin(payload.to_string())
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("brain: hook post-write:"), "{said}");
    assert!(marked(&db, "plans/a.md", b"one\n"));
}

#[test]
fn a_capture_kept_into_a_synced_folder_stays_an_agents() {
    let (h, db) = in_a_team();
    let kept = h.vault.path().join("3-permanent");
    fs::create_dir_all(&kept).unwrap();
    State::open(&db)
        .unwrap()
        .set_folder(brain_wire::Id([8; 16]), in_vault(&h, "3-permanent"))
        .unwrap();
    let out = h.brain().args(["add", "kept for all"]).output().unwrap();
    let rel = String::from_utf8(out.stdout).unwrap().trim().to_string();
    let name = rel.rsplit('/').next().unwrap();
    let bytes = fs::read(h.vault.path().join(&rel)).unwrap();
    h.brain()
        .args(["inbox", "keep", &rel, "--to", "permanent"])
        .assert()
        .success();
    assert!(marked(&db, &format!("3-permanent/{name}"), &bytes));
    assert!(!marked(&db, &rel, &bytes));
}

#[test]
fn a_confirmed_note_is_marked_as_an_agents() {
    let (h, db) = in_a_team();
    h.put("plans/plan.md", "---\ntitle: Plan\n---\nmonday\n");
    h.brain().args(["index"]).assert().success();
    let mut server = Mcp::start_with(&h, &[]);
    let (text, err) = server.text("confirm", json!({"target": "plans/plan.md"}));
    assert!(!err, "{text}");
    let now = fs::read(h.vault.path().join("plans/plan.md")).unwrap();
    assert!(marked(&db, "plans/plan.md", &now));
}

// Only a disk that folds case answers to the other spelling.
#[cfg(target_os = "macos")]
#[test]
fn a_path_spelled_in_another_case_is_marked_as_the_disk_spells_it() {
    let (h, db) = in_a_team();
    h.put("plans/Agreed.md", "one\n");
    hook(&h, &h.vault.path().join("plans/agreed.md"));
    assert!(marked(&db, "plans/Agreed.md", b"one\n"));
}
