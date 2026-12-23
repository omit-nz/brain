use std::fs;
use std::io::Write;
use std::path::Path;

use super::Home;
use super::import::snapshot;

/// A made-up ChatGPT export: one conversation, written as the provider writes it.
fn chatgpt_zip(dir: &Path) -> std::path::PathBuf {
    let conversations = serde_json::json!([{
        "title": "Garden plan", "create_time": 1_767_225_600.5, "update_time": 1_767_312_000.0,
        "conversation_id": "c-1", "current_node": "b",
        "mapping": {
            "root": {"id": "root", "message": null, "parent": null, "children": ["a"]},
            "a": {"id": "a", "parent": "root", "children": ["b"], "message": {
                "author": {"role": "user"}, "recipient": "all",
                "content": {"content_type": "text", "parts": ["what grows in shade?"]}}},
            "b": {"id": "b", "parent": "a", "children": [], "message": {
                "author": {"role": "assistant"}, "recipient": "all",
                "content": {"content_type": "text", "parts": ["Ferns."]}}}
        }
    }]);
    let path = dir.join("export.zip");
    let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
    zip.start_file(
        "export\\conversations.json",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    zip.write_all(conversations.to_string().as_bytes()).unwrap();
    zip.finish().unwrap();
    path
}

#[test]
fn an_export_becomes_notes_and_a_second_run_changes_nothing() {
    let h = Home::new();
    h.init();
    let src = tempfile::tempdir().unwrap();
    let zip = chatgpt_zip(src.path());
    let out = h.run(&["import", "chatgpt", zip.to_str().unwrap()]);
    assert!(
        out.contains("1 conversation read; 1 new, 0 updated, 0 unchanged"),
        "{out}"
    );
    let first = snapshot(&h.vault.path().join("ai-history"));
    assert_eq!(first.len(), 1);
    let (name, bytes) = first.iter().next().unwrap();
    assert!(name.starts_with("chatgpt/2026-01-01-"), "{name}");
    let text = String::from_utf8(bytes.clone()).unwrap();
    assert!(
        text.contains("**You**\n\nwhat grows in shade?\n\n**ChatGPT**\n\nFerns."),
        "{text}"
    );

    let again = h.run(&["import", "chatgpt", zip.to_str().unwrap()]);
    assert!(again.contains("0 new, 0 updated, 1 unchanged"), "{again}");
    assert_eq!(snapshot(&h.vault.path().join("ai-history")), first);
}

#[test]
fn what_brain_does_not_know_is_named_in_the_summary() {
    let h = Home::new();
    h.init();
    let src = tempfile::tempdir().unwrap();
    let conversations = serde_json::json!([{
        "uuid": "u", "name": "n", "created_at": "2026-01-01T00:00:00Z",
        "chat_messages": [
            {"uuid": "a", "sender": "human", "text": "hi"},
            {"uuid": "b", "sender": "assistant", "text": "yo",
             "content": [{"type": "hologram"}]}
        ]
    }]);
    let zip = zip_of(
        src.path(),
        &[("conversations.json", conversations.to_string())],
    );
    let out = h.run(&["import", "claude", zip.to_str().unwrap()]);
    assert!(
        out.contains("kinds brain does not know: block hologram (1)"),
        "{out}"
    );
}

#[test]
fn pasted_memories_become_one_note() {
    let h = Home::new();
    h.init();
    let pasted = h.user.path().join("memory.txt");
    fs::write(&pasted, "\u{feff}likes short reports\n").unwrap();
    let out = h.run(&["import", "chatgpt", "--memory", pasted.to_str().unwrap()]);
    assert!(out.contains("1 new"), "{out}");
    let note =
        fs::read_to_string(h.vault.path().join("ai-history/chatgpt/chatgpt-memory.md")).unwrap();
    assert!(note.contains("likes short reports"), "{note}");
    assert!(!note.contains('\u{feff}'));
}

fn zip_of(dir: &Path, entries: &[(&str, String)]) -> std::path::PathBuf {
    let path = dir.join("export.zip");
    let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
    for (name, text) in entries {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
    path
}

#[test]
fn a_claude_export_gives_its_conversations_and_its_memory() {
    let h = Home::new();
    h.init();
    let src = tempfile::tempdir().unwrap();
    let conversations = serde_json::json!([{
        "uuid": "u-1", "name": "Budget", "created_at": "2026-01-01T00:00:00Z",
        "updated_at": "2026-01-01T00:10:00Z",
        "chat_messages": [
            {"uuid": "m1", "sender": "human", "text": "hi"},
            {"uuid": "m2", "sender": "assistant", "text": "hello"}
        ]
    }]);
    let memories = serde_json::json!([{"conversations_memory": "likes short reports",
        "project_memories": {}, "account_uuid": "a"}]);
    let zip = zip_of(
        src.path(),
        &[
            ("conversations.json", conversations.to_string()),
            ("memories.json", memories.to_string()),
        ],
    );
    let out = h.run(&["import", "claude", zip.to_str().unwrap()]);
    assert!(out.contains("2 new"), "{out}");
    let notes = snapshot(&h.vault.path().join("ai-history/claude"));
    assert_eq!(notes.len(), 2, "{:?}", notes.keys());
    let memory = String::from_utf8(notes["claude-memory.md"].clone()).unwrap();
    assert!(memory.contains("likes short reports"), "{memory}");
}

#[test]
fn a_gemini_takeout_gives_a_conversation_per_link() {
    let h = Home::new();
    h.init();
    let src = tempfile::tempdir().unwrap();
    let activity = serde_json::json!([{
        "header": "Gemini Apps", "title": "Prompted hello", "time": "2026-01-01T00:00:00.000Z",
        "products": ["Gemini Apps"],
        "details": [{"name": "x", "url": "https://gemini.google.com/app/abc"}],
        "safeHtmlItem": [{"html": "<p>Hi there.</p>"}]
    }]);
    let zip = zip_of(
        src.path(),
        &[(
            "Takeout/My Activity/Gemini Apps/MyActivity.json",
            activity.to_string(),
        )],
    );
    let out = h.run(&["import", "gemini", zip.to_str().unwrap()]);
    assert!(out.contains("1 conversation read; 1 new"), "{out}");
    let notes = snapshot(&h.vault.path().join("ai-history/gemini"));
    let text = String::from_utf8(notes.values().next().unwrap().clone()).unwrap();
    assert!(text.contains("**Gemini**\n\nHi there."), "{text}");
}

#[test]
fn a_takeout_with_html_only_says_what_to_choose() {
    let h = Home::new();
    h.init();
    let src = tempfile::tempdir().unwrap();
    let zip = zip_of(
        src.path(),
        &[(
            "Takeout/My Activity/Gemini Apps/MyActivity.html",
            "<html>".into(),
        )],
    );
    let out = h
        .brain()
        .args(["import", "gemini", zip.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("JSON"), "{err}");
}

#[test]
fn an_export_with_nothing_to_read_is_refused_and_writes_nothing() {
    let h = Home::new();
    h.init();
    let src = tempfile::tempdir().unwrap();
    let zip = zip_of(src.path(), &[("user.json", "{}".into())]);
    let out = h
        .brain()
        .args(["import", "chatgpt", zip.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(!h.vault.path().join("ai-history").exists());
}

/// Each provider's history, what a tool of that provider is called as a caller, and a word only
/// that history holds.
const PROVIDERS: [(&str, &str, &str); 3] = [
    ("chatgpt", "openai", "quokkagarden"),
    ("claude", "anthropic", "peonybudget"),
    ("gemini", "google", "fernrota"),
];

/// An export of one conversation about `word`, as `provider` writes it.
pub(super) fn export_about(dir: &Path, provider: &str, word: &str) -> std::path::PathBuf {
    let (name, export) = match provider {
        "chatgpt" => (
            "conversations.json",
            serde_json::json!([{
                "title": "Plans", "create_time": 1_767_225_600.5, "update_time": 1_767_312_000.0,
                "conversation_id": "c-1", "current_node": "a",
                "mapping": {"a": {"parent": null, "message": {
                    "author": {"role": "user"}, "recipient": "all",
                    "content": {"content_type": "text", "parts": [word]}}}}
            }]),
        ),
        "claude" => (
            "conversations.json",
            serde_json::json!([{
                "uuid": "u-1", "name": "Plans", "created_at": "2026-01-01T00:00:00Z",
                "updated_at": "2026-01-01T00:10:00Z",
                "chat_messages": [{"uuid": "m1", "sender": "human", "text": word}]
            }]),
        ),
        _ => (
            "My Activity.json",
            serde_json::json!([{
                "header": "Gemini Apps", "title": format!("Prompted {word}"),
                "time": "2026-01-01T00:00:00.000Z", "products": ["Gemini Apps"],
                "details": [{"name": "https://gemini.google.com/app/abc", "url": "https://gemini.google.com/app/abc"}],
                "safeHtmlItem": [{"html": "<p>Noted.</p>"}]
            }]),
        ),
    };
    zip_of(dir, &[(name, export.to_string())])
}

/// Imports `provider`'s history about `word` as the person, and gives what was said: once a
/// history is floored, a tool's shell is below that floor and imports nothing.
fn imported(h: &Home, provider: &str, word: &str) -> String {
    let src = tempfile::tempdir().unwrap();
    let zip = export_about(src.path(), provider, word);
    let mut c = h.command();
    c.args(["import", provider, zip.to_str().unwrap()]);
    super::at_terminal(c)
}

/// The floor file of `provider`'s history.
fn floor_file(h: &Home, provider: &str) -> std::path::PathBuf {
    h.vault
        .path()
        .join("ai-history")
        .join(provider)
        .join(".brain-floor.toml")
}

fn floor_held(h: &Home, provider: &str) -> toml::Table {
    let text = fs::read_to_string(floor_file(h, provider)).unwrap();
    text.parse().unwrap()
}

#[test]
fn imported_history_is_floored_to_its_providers_tools_and_accepted() {
    let h = Home::with_floors();
    h.init();
    for (provider, caller, word) in PROVIDERS {
        let said = imported(&h, provider, word);
        let line = format!(
            "ai-history/{provider} is read only by {caller}'s tools, and by you at a terminal."
        );
        assert!(said.contains(&line), "{said}");
        let floor = floor_held(&h, provider);
        assert_eq!(floor["min_tier"].as_str(), Some("consumer"), "{floor}");
        assert_eq!(
            floor["providers"],
            toml::Value::from(vec![caller]),
            "{floor}"
        );
        assert!(
            floor.contains_key("id") && !floor.contains_key("people"),
            "{floor}"
        );
        // A second run leaves it, and says nothing of it.
        let written = fs::read_to_string(floor_file(&h, provider)).unwrap();
        let again = imported(&h, provider, word);
        assert!(!again.contains("read only by"), "{again}");
        assert_eq!(
            fs::read_to_string(floor_file(&h, provider)).unwrap(),
            written
        );
    }
    h.run(&["index"]);
    for (provider, _, word) in PROVIDERS {
        let note = format!("ai-history/{provider}/");
        // The shell of a tool brain cannot place finds nothing; the person finds it.
        let shell = h.run(&["search", word, "--json"]);
        assert!(!shell.contains(&note), "{shell}");
        let mut c = h.command();
        c.args(["search", word, "--json"]);
        let out = super::at_terminal(c);
        assert!(out.contains(&note), "{out}");
    }
    // Accepted as written, so status has nothing to say of it.
    let mut c = h.command();
    c.args(["status"]);
    let status = super::at_terminal(c);
    assert!(!status.contains("floor of"), "{status}");
}

/// The floor is brain's own and only makes the folder stricter, so it is accepted before the first
/// note: an import that fails after it leaves nothing for the person to settle.
#[test]
fn an_import_that_fails_leaves_its_floor_accepted() {
    let there = Home::new();
    there.init();
    imported(&there, "claude", "peonybudget");
    let folder = there.vault.path().join("ai-history/claude");
    let note = fs::read_dir(folder).unwrap().next().unwrap().unwrap();

    let h = Home::with_floors();
    h.init();
    // A folder where the note goes.
    let taken = h
        .vault
        .path()
        .join("ai-history/claude")
        .join(note.file_name());
    fs::create_dir_all(&taken).unwrap();
    let src = tempfile::tempdir().unwrap();
    let zip = export_about(src.path(), "claude", "peonybudget");
    let out = h
        .brain()
        .env("BRAIN_TEST_TERMINAL", "1")
        .args(["import", "claude", zip.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!out.status.success(), "{out:?}");
    let held = floor_held(&h, "claude");
    let index = brain_index::Index::open_as_owner(&h.home.path().join("data")).unwrap();
    let accepted = index.accepted_floor("ai-history/claude").unwrap();
    assert_eq!(accepted.unwrap().id.as_deref(), held["id"].as_str());
    drop(index);
    fs::remove_dir(taken).unwrap();
    imported(&h, "claude", "peonybudget");
    assert_eq!(floor_held(&h, "claude"), held);
}

#[test]
fn an_import_never_writes_a_floor_looser_than_the_one_accepted() {
    let h = Home::with_floors();
    h.init();
    imported(&h, "gemini", "fernrota");
    h.run(&["index"]);
    let mut set = h.command();
    set.args([
        "floor",
        "set",
        "ai-history/gemini",
        "--min-tier",
        "commercial",
    ]);
    set.args(["--providers", "google"])
        .env("BRAIN_TEST_TERMINAL", "1");
    let out = assert_cmd::Command::from_std(set)
        .write_stdin("yes ai-history/gemini\n")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    // Gone, as a tool that writes files can make it: the accepted floor is written back.
    fs::remove_file(floor_file(&h, "gemini")).unwrap();
    imported(&h, "gemini", "fernrota");
    let floor = floor_held(&h, "gemini");
    assert_eq!(floor["min_tier"].as_str(), Some("commercial"), "{floor}");
    assert_eq!(floor["providers"], toml::Value::from(vec!["google"]));
}

/// A floor accepted looser than the history is wished, whose file is gone, is not written back as
/// it stood.
#[test]
fn an_import_narrows_a_looser_accepted_floor_to_the_one_it_wishes() {
    let h = Home::with_floors();
    h.init();
    fs::create_dir_all(h.vault.path().join("ai-history/claude")).unwrap();
    let mut set = h.command();
    set.args([
        "floor",
        "set",
        "ai-history/claude",
        "--min-tier",
        "consumer",
    ])
    .env("BRAIN_TEST_TERMINAL", "1");
    let out = assert_cmd::Command::from_std(set)
        .write_stdin("yes ai-history/claude\n")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    fs::remove_file(floor_file(&h, "claude")).unwrap();
    imported(&h, "claude", "peonybudget");
    let floor = floor_held(&h, "claude");
    assert_eq!(floor["min_tier"].as_str(), Some("consumer"), "{floor}");
    assert_eq!(floor["providers"], toml::Value::from(vec!["anthropic"]));
}

#[test]
fn a_floor_file_already_in_a_history_folder_is_left_as_it_is() {
    let h = Home::with_floors();
    h.init();
    let theirs = "id = \"mine\"\nmin_tier = \"owner\"\n";
    h.put("ai-history/claude/.brain-floor.toml", theirs);
    let said = imported(&h, "claude", "peonybudget");
    assert!(!said.contains("read only by"), "{said}");
    assert_eq!(
        fs::read_to_string(floor_file(&h, "claude")).unwrap(),
        theirs
    );
}

#[cfg(unix)]
#[test]
fn a_tool_of_the_provider_that_wrote_a_history_is_the_one_that_finds_it() {
    let h = Home::with_floors();
    h.init();
    super::connect::install(&h);
    for (provider, _, word) in PROVIDERS {
        imported(&h, provider, word);
    }
    h.run(&["index"]);
    for (_, caller, _) in PROVIDERS {
        let config = super::callers::config_folder(caller);
        let id = super::callers::seat_of(&h, caller, config.path());
        let env = [("CLAUDE_CONFIG_DIR", config.path().to_str().unwrap())];
        let mut m = super::mcp::Mcp::through(&h, "other", &env, &["--caller", &id]);
        for (provider, wrote, word) in PROVIDERS {
            let found = super::callers::search(&mut m, word);
            let note = format!("ai-history/{provider}/");
            assert_eq!(found.contains(&note), wrote == caller, "{caller}: {found}");
        }
    }
}

/// An index of another notes folder holds that folder's floors, so an import trusts none of them.
#[test]
fn an_import_writes_nothing_into_a_vault_the_index_does_not_hold() {
    let h = Home::with_floors();
    h.init();
    let other = tempfile::tempdir().unwrap();
    let other = other.path().canonicalize().unwrap();
    let path = h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    let kept: Vec<&str> = config
        .lines()
        .filter(|line| !line.starts_with("vault = "))
        .collect();
    fs::write(
        &path,
        format!("vault = {}\n{}", serde_json::json!(other), kept.join("\n")),
    )
    .unwrap();
    let src = tempfile::tempdir().unwrap();
    let zip = export_about(src.path(), "claude", "ferns");
    h.brain()
        .env("BRAIN_TEST_TERMINAL", "1")
        .args(["import", "claude", zip.to_str().unwrap()])
        .assert()
        .failure();
    assert!(!other.join("ai-history").exists());
}
