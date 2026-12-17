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
    // The history's note, and the floor file that keeps it to ChatGPT's own tools.
    assert_eq!(first.len(), 2, "{:?}", first.keys());
    let (name, bytes) = first
        .iter()
        .find(|(name, _)| !name.ends_with(".brain-floor.toml"))
        .unwrap();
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
    let mut notes = snapshot(&h.vault.path().join("ai-history/claude"));
    notes.remove(".brain-floor.toml");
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
    let mut notes = snapshot(&h.vault.path().join("ai-history/gemini"));
    notes.remove(".brain-floor.toml");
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

/// What each provider's history is named by when a tool of that provider asks.
const PROVIDERS: [(&str, &str, &str); 3] = [
    ("chatgpt", "openai", "quokkagarden"),
    ("claude", "anthropic", "peonybudget"),
    ("gemini", "google", "fernrota"),
];

/// An export of one conversation about `word`, as `provider` writes it.
fn export_about(dir: &Path, provider: &str, word: &str) -> std::path::PathBuf {
    let entries = match provider {
        "chatgpt" => vec![(
            "conversations.json",
            serde_json::json!([{
                "title": "Plans", "create_time": 1_767_225_600.5, "update_time": 1_767_312_000.0,
                "conversation_id": "c-1", "current_node": "b",
                "mapping": {
                    "root": {"id": "root", "message": null, "parent": null, "children": ["a"]},
                    "a": {"id": "a", "parent": "root", "children": ["b"], "message": {
                        "author": {"role": "user"}, "recipient": "all",
                        "content": {"content_type": "text", "parts": [word]}}},
                    "b": {"id": "b", "parent": "a", "children": [], "message": {
                        "author": {"role": "assistant"}, "recipient": "all",
                        "content": {"content_type": "text", "parts": ["Noted."]}}}
                }
            }])
            .to_string(),
        )],
        "claude" => vec![(
            "conversations.json",
            serde_json::json!([{
                "uuid": "u-1", "name": "Plans", "created_at": "2026-01-01T00:00:00Z",
                "updated_at": "2026-01-01T00:10:00Z",
                "chat_messages": [
                    {"uuid": "m1", "sender": "human", "text": word},
                    {"uuid": "m2", "sender": "assistant", "text": "Noted."}
                ]
            }])
            .to_string(),
        )],
        _ => vec![(
            "My Activity.json",
            serde_json::json!([{
                "header": "Gemini Apps", "title": format!("Prompted {word}"),
                "time": "2026-01-01T00:00:00.000Z", "products": ["Gemini Apps"],
                "details": [{"name": "https://gemini.google.com/app/abc", "url": "https://gemini.google.com/app/abc"}],
                "safeHtmlItem": [{"html": "<p>Noted.</p>"}]
            }])
            .to_string(),
        )],
    };
    zip_of(dir, &entries)
}

/// A set up home with each provider's history imported and indexed, and a consumer tool of each
/// provider connected; the ids come back by provider name.
fn histories() -> (Home, std::collections::BTreeMap<&'static str, String>) {
    let h = Home::new();
    h.init();
    super::connect::install(&h);
    for (provider, _, word) in PROVIDERS {
        let src = tempfile::tempdir().unwrap();
        let zip = export_about(src.path(), provider, word);
        h.run(&["import", provider, zip.to_str().unwrap()]);
    }
    h.run(&["index"]);
    let ids = PROVIDERS
        .iter()
        .map(|(_, caller, _)| {
            let config = super::callers::config_folder(caller);
            (*caller, super::callers::seat_of(&h, caller, config.path()))
        })
        .collect();
    (h, ids)
}

/// What a server run as `id` (or as no one) answers to a search for `word`.
fn found_by(h: &Home, id: Option<&str>, word: &str) -> String {
    let mut m = match id {
        Some(id) => super::mcp::Mcp::spawn(h, &[], &["--caller", id]),
        None => super::mcp::Mcp::start(h),
    };
    super::callers::search(&mut m, word)
}

fn only_the_providers_own_tool_finds(provider: &str) {
    let (h, ids) = histories();
    let (_, own, word) = PROVIDERS.iter().find(|p| p.0 == provider).unwrap();
    let path = format!("ai-history/{provider}/");
    // The tool of the provider that wrote it finds it: the control for every refusal below.
    assert!(found_by(&h, Some(&ids[own]), word).contains(&path));
    // Every other provider's tool, and one brain does not know, finds nothing of it.
    for (_, other, _) in PROVIDERS.iter().filter(|p| p.1 != *own) {
        let text = found_by(&h, Some(&ids[other]), word);
        assert!(
            !text.contains(&path) && !text.contains(word),
            "{other}: {text}"
        );
    }
    let nobody = found_by(&h, None, word);
    assert!(
        !nobody.contains(&path) && !nobody.contains(word),
        "{nobody}"
    );
    let made_up = found_by(&h, Some(&"ab".repeat(16)), word);
    assert!(!made_up.contains(&path), "{made_up}");
    // The person at a terminal reads all of it.
    for (slug, _, word) in PROVIDERS {
        assert!(
            h.run(&["search", word, "--json"])
                .contains(&format!("ai-history/{slug}/")),
        );
    }
}

#[test]
fn chatgpt_history_is_found_only_by_an_openai_tool_or_the_person() {
    only_the_providers_own_tool_finds("chatgpt");
}

#[test]
fn claude_history_is_found_only_by_an_anthropic_tool_or_the_person() {
    only_the_providers_own_tool_finds("claude");
}

#[test]
fn gemini_history_is_found_only_by_a_google_tool_or_the_person() {
    only_the_providers_own_tool_finds("gemini");
}

#[test]
fn a_second_import_leaves_the_floor_file_and_the_floor_in_force() {
    let (h, ids) = histories();
    let file = h.vault.path().join("ai-history/gemini/.brain-floor.toml");
    let written = fs::read_to_string(&file).unwrap();
    let held: toml::Table = written.parse().unwrap();
    assert_eq!(held["min_tier"].as_str(), Some("consumer"), "{written}");
    assert_eq!(
        held["providers"].as_array().unwrap(),
        &[toml::Value::from("google")],
        "{written}"
    );
    assert!(held.get("people").is_none(), "{written}");
    let src = tempfile::tempdir().unwrap();
    let zip = export_about(src.path(), "gemini", "fernrota");
    let out = h.run(&["import", "gemini", zip.to_str().unwrap()]);
    assert!(out.contains("0 new, 0 updated, 1 unchanged"), "{out}");
    assert!(!out.contains("floor"), "{out}");
    assert_eq!(fs::read_to_string(&file).unwrap(), written);
    h.run(&["index"]);
    assert!(found_by(&h, Some(&ids["google"]), "fernrota").contains("ai-history/gemini/"));
    assert!(!found_by(&h, Some(&ids["openai"]), "fernrota").contains("ai-history/gemini/"));
}

#[test]
fn a_floor_the_person_set_is_not_written_over_by_an_import() {
    let (h, ids) = histories();
    // Stricter: only a commercial google tool, set by the person at a terminal.
    let mut set = h.command();
    set.args([
        "floor",
        "set",
        "ai-history/gemini",
        "--min-tier",
        "commercial",
        "--providers",
        "google",
    ]);
    let out = super::callers::typed(set, "yes ai-history/gemini\n");
    assert!(out.status.success(), "{}", super::callers::said(&out));
    let file = h.vault.path().join("ai-history/gemini/.brain-floor.toml");
    let strict = fs::read_to_string(&file).unwrap();
    // A new conversation arrives in a re-import: the notes change, the floor does not.
    let src = tempfile::tempdir().unwrap();
    let zip = export_about(src.path(), "gemini", "fernrota");
    h.run(&["import", "gemini", zip.to_str().unwrap()]);
    assert_eq!(fs::read_to_string(&file).unwrap(), strict);
    h.run(&["index"]);
    // The consumer google tool no longer meets it; the person still does.
    assert!(!found_by(&h, Some(&ids["google"]), "fernrota").contains("ai-history/gemini/"));
    assert!(
        h.run(&["search", "fernrota", "--json"])
            .contains("ai-history/gemini/")
    );
}

#[test]
fn a_floor_file_changed_looser_by_hand_is_left_as_it_is_and_the_accepted_floor_holds() {
    let (h, ids) = histories();
    let file = h.vault.path().join("ai-history/gemini/.brain-floor.toml");
    let written = fs::read_to_string(&file).unwrap();
    let id = written.parse::<toml::Table>().unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    // What a model that can write a vault file might leave: no providers list.
    let loose = format!("id = \"{id}\"\nmin_tier = \"consumer\"\n");
    fs::write(&file, &loose).unwrap();
    let src = tempfile::tempdir().unwrap();
    let zip = export_about(src.path(), "gemini", "fernrota");
    h.run(&["import", "gemini", zip.to_str().unwrap()]);
    h.run(&["index"]);
    assert_eq!(fs::read_to_string(&file).unwrap(), loose);
    assert!(!found_by(&h, Some(&ids["openai"]), "fernrota").contains("ai-history/gemini/"));
    assert!(found_by(&h, Some(&ids["google"]), "fernrota").contains("ai-history/gemini/"));
}

#[test]
fn deleting_the_floor_file_does_not_open_the_history_and_an_import_writes_it_again() {
    let (h, ids) = histories();
    let file = h.vault.path().join("ai-history/gemini/.brain-floor.toml");
    fs::remove_file(&file).unwrap();
    h.run(&["index"]);
    assert!(!found_by(&h, Some(&ids["openai"]), "fernrota").contains("ai-history/gemini/"));
    assert!(!found_by(&h, None, "fernrota").contains("ai-history/gemini/"));
    assert!(found_by(&h, Some(&ids["google"]), "fernrota").contains("ai-history/gemini/"));
    let src = tempfile::tempdir().unwrap();
    let zip = export_about(src.path(), "gemini", "fernrota");
    h.run(&["import", "gemini", zip.to_str().unwrap()]);
    assert!(file.is_file(), "the floor file was not written again");
    h.run(&["index"]);
    assert!(!found_by(&h, Some(&ids["openai"]), "fernrota").contains("ai-history/gemini/"));
    assert!(found_by(&h, Some(&ids["google"]), "fernrota").contains("ai-history/gemini/"));
}
