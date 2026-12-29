use std::fs;
use std::io::Write;
use std::path::Path;

use super::Home;
use super::import::{link_dir, snapshot};

/// A made-up ChatGPT export: one conversation, written as the provider writes it.
pub(crate) fn chatgpt_zip(dir: &Path) -> std::path::PathBuf {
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
    let memory = String::from_utf8(notes["claude-export-memory.md"].clone()).unwrap();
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

/// A ChatGPT export of two conversations; the second has `more` as a further question, if any.
#[cfg(unix)]
fn two_conversations(dir: &Path, more: Option<&str>) -> std::path::PathBuf {
    let convo = |id: &str, title: &str, ask: &str, extra: Option<&str>| {
        let mut mapping = serde_json::json!({
            "root": {"id": "root", "message": null, "parent": null, "children": ["a"]},
            "a": {"id": "a", "parent": "root", "children": [], "message": {
                "author": {"role": "user"}, "recipient": "all",
                "content": {"content_type": "text", "parts": [ask]}}}
        });
        let mut current = "a";
        if let Some(extra) = extra {
            mapping["a"]["children"] = serde_json::json!(["b"]);
            mapping["b"] = serde_json::json!({"id": "b", "parent": "a", "children": [], "message": {
                "author": {"role": "user"}, "recipient": "all",
                "content": {"content_type": "text", "parts": [extra]}}});
            current = "b";
        }
        serde_json::json!({
            "title": title, "create_time": 1_767_225_600.0, "update_time": 1_767_312_000.0,
            "conversation_id": id, "current_node": current, "mapping": mapping
        })
    };
    let all = serde_json::json!([
        convo("c-1", "Apples", "when do apples flower?", None),
        convo("c-2", "Beans", "how deep are beans sown?", more),
    ]);
    zip_of(dir, &[("conversations.json", all.to_string())])
}

#[cfg(unix)]
#[test]
fn a_linked_note_does_not_stop_the_import() {
    let h = Home::new();
    h.init();
    let src = tempfile::tempdir().unwrap();
    let first = two_conversations(src.path(), None);
    let out = h.run(&["import", "chatgpt", first.to_str().unwrap()]);
    assert!(out.contains("2 new"), "{out}");
    let notes = h.vault.path().join("ai-history");
    let names: Vec<String> = snapshot(&notes).into_keys().collect();
    assert_eq!(names.len(), 2, "{names:?}");
    // The first note by name, moved out of the vault and linked back.
    let linked = notes.join(&names[0]);
    let outside = tempfile::tempdir().unwrap();
    let away = outside.path().join("moved.md");
    fs::rename(&linked, &away).unwrap();
    std::os::unix::fs::symlink(&away, &linked).unwrap();
    let before = fs::read(&away).unwrap();
    let src2 = tempfile::tempdir().unwrap();
    let grown = two_conversations(src2.path(), Some("and how far apart?"));
    let out = h.run(&["import", "chatgpt", grown.to_str().unwrap()]);
    assert!(out.contains("0 new, 1 updated, 0 unchanged"), "{out}");
    assert!(
        out.contains(&format!(
            "left as you changed them:\n  ai-history/{}",
            names[0]
        )),
        "{out}"
    );
    assert_eq!(fs::read(&away).unwrap(), before);
    let second = fs::read_to_string(notes.join(&names[1])).unwrap();
    assert!(second.contains("and how far apart?"), "{second}");
}

#[cfg(unix)]
#[test]
fn a_linked_provider_folder_stops_the_import_and_reads_nothing_through_it() {
    let h = Home::new();
    h.init();
    let src = tempfile::tempdir().unwrap();
    let export = two_conversations(src.path(), None);
    let out = h.run(&["import", "chatgpt", export.to_str().unwrap()]);
    assert!(out.contains("2 new"), "{out}");
    // The provider's folder, moved out of the notes folder and linked back.
    let folder = h.vault.path().join("ai-history/chatgpt");
    let outside = tempfile::tempdir().unwrap();
    let away = outside.path().join("chatgpt");
    fs::rename(&folder, &away).unwrap();
    std::os::unix::fs::symlink(&away, &folder).unwrap();
    let before = snapshot(&away);
    assert_eq!(before.len(), 2, "{:?}", before.keys());
    let out = h
        .brain()
        .args(["import", "chatgpt", export.to_str().unwrap()])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success(),
        "the import went through the link: {err}"
    );
    assert!(err.contains("ai-history/chatgpt is a link"), "{err}");
    assert_eq!(snapshot(&away), before);
}

/// The folders on the way are asked before the note: behind a linked one, notes that are links
/// themselves were counted as the person's, and the import went on.
#[cfg(unix)]
#[test]
fn a_linked_folder_stops_the_import_where_the_notes_behind_it_are_links_too() {
    for linked in ["ai-history", "ai-history/chatgpt"] {
        let h = Home::new();
        h.init();
        let src = tempfile::tempdir().unwrap();
        let export = two_conversations(src.path(), None);
        let out = h.run(&["import", "chatgpt", export.to_str().unwrap()]);
        assert!(out.contains("2 new"), "{out}");
        let outside = tempfile::tempdir().unwrap();
        let notes = h.vault.path().join("ai-history/chatgpt");
        for name in snapshot(&notes).into_keys() {
            let away = outside.path().join(&name);
            fs::rename(notes.join(&name), &away).unwrap();
            std::os::unix::fs::symlink(&away, notes.join(&name)).unwrap();
        }
        let folder = h.vault.path().join(linked);
        let away = outside.path().join("folder");
        fs::rename(&folder, &away).unwrap();
        std::os::unix::fs::symlink(&away, &folder).unwrap();
        let out = h
            .brain()
            .args(["import", "chatgpt", export.to_str().unwrap()])
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "it went on: {out:?}");
        assert!(err.contains(&format!("{linked} is a link")), "{err}");
    }
}

/// Another brain command holds the writer lock and no daemon runs, so nothing indexes the notes
/// until the person runs `brain index`.
#[test]
fn an_import_beside_another_writer_says_to_run_brain_index() {
    let h = Home::new();
    h.init();
    let src = tempfile::tempdir().unwrap();
    let zip = chatgpt_zip(src.path());
    let data = h.home.path().join("data");
    fs::create_dir_all(&data).unwrap();
    let _writer = brain_platform::fs::Lock::acquire(&data.join("writer.lock")).unwrap();
    let out = h.run(&["import", "chatgpt", zip.to_str().unwrap()]);
    assert!(out.contains("1 new"), "{out}");
    assert!(
        out.contains("run `brain index` once the other brain command finishes"),
        "{out}"
    );
    assert!(
        !out.contains("brain's daemon"),
        "the writer here is no daemon: {out}"
    );
}

/// A note brain would withhold stops nothing: behind a linked folder there is nothing to look at.
#[test]
fn a_conversation_holding_a_key_stops_nothing_behind_a_linked_folder() {
    let h = Home::new();
    h.init();
    let src = tempfile::tempdir().unwrap();
    let ask = format!("my key is sk-{}", "a1B2c3D4e5".repeat(5));
    let all = serde_json::json!([{
        "title": "Keys", "create_time": 1_767_225_600, "conversation_id": "c-1",
        "current_node": "a",
        "mapping": {"a": {"parent": null, "message": {
            "author": {"role": "user"}, "recipient": "all",
            "content": {"content_type": "text", "parts": [ask]}}}}
    }]);
    let zip = zip_of(src.path(), &[("conversations.json", all.to_string())]);
    let outside = src.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::create_dir(h.vault.path().join("ai-history")).unwrap();
    link_dir(&outside, &h.vault.path().join("ai-history/chatgpt"));
    let out = h.run(&["import", "chatgpt", zip.to_str().unwrap()]);
    assert!(
        out.contains("not copied, they look like they hold a key or password:"),
        "{out}"
    );
    assert!(snapshot(&outside).is_empty());
}

/// The path of the second note the conversation of the one note in `h` would become.
fn second_part(h: &Home) -> std::path::PathBuf {
    let folder = h.vault.path().join("ai-history/chatgpt");
    let first = snapshot(&folder).into_keys().next().unwrap();
    folder.join(format!("{}-2.md", first.strip_suffix(".md").unwrap()))
}

#[test]
fn a_folder_named_as_a_later_part_does_not_stop_the_import() {
    for linked in [false, true] {
        let h = Home::new();
        h.init();
        let src = tempfile::tempdir().unwrap();
        let zip = chatgpt_zip(src.path());
        h.run(&["import", "chatgpt", zip.to_str().unwrap()]);
        let part = second_part(&h);
        if linked {
            link_dir(src.path(), &part);
        } else {
            fs::create_dir(&part).unwrap();
        }
        let out = h.run(&["import", "chatgpt", zip.to_str().unwrap()]);
        assert!(out.contains("0 new, 0 updated, 1 unchanged"), "{out}");
    }
}

/// The conversation of `chatgpt_zip` with no time of its last change, which a dated note holds back.
#[cfg(unix)]
fn undated_zip(dir: &Path) -> std::path::PathBuf {
    let undated = serde_json::json!([{
        "title": "Garden plan", "create_time": 1_767_225_600, "conversation_id": "c-1",
        "current_node": "a",
        "mapping": {"a": {"parent": null, "message": {
            "author": {"role": "user"}, "recipient": "all",
            "content": {"content_type": "text", "parts": ["what grows in shade?"]}}}}
    }]);
    zip_of(dir, &[("conversations.json", undated.to_string())])
}

/// What a link leads to is not read: a copy of the very note there is not "unchanged", and does not
/// hold an undated export back as a dated note would.
#[cfg(unix)]
#[test]
fn a_link_where_a_note_goes_is_kept_unread() {
    let h = Home::new();
    h.init();
    let src = tempfile::tempdir().unwrap();
    let zip = chatgpt_zip(src.path());
    h.run(&["import", "chatgpt", zip.to_str().unwrap()]);
    let folder = h.vault.path().join("ai-history/chatgpt");
    let note = folder.join(snapshot(&folder).into_keys().next().unwrap());
    let other = tempfile::tempdir().unwrap();
    let undated = undated_zip(other.path());
    let outside = src.path().join("outside.md");
    fs::copy(&note, &outside).unwrap();
    for there in [true, false] {
        fs::remove_file(&note).unwrap();
        if !there {
            fs::remove_file(&outside).unwrap();
        }
        std::os::unix::fs::symlink(&outside, &note).unwrap();
        for zip in [&zip, &undated] {
            let out = h.run(&["import", "chatgpt", zip.to_str().unwrap()]);
            assert!(out.contains("0 new, 0 updated, 0 unchanged"), "{out}");
            assert!(out.contains("left as you changed them:"), "{out}");
            assert!(!out.contains("left as a dated export"), "{out}");
        }
        assert!(fs::symlink_metadata(&note).unwrap().is_symlink());
        assert_eq!(outside.exists(), there);
    }
}

/// The notes in a folder a link leads to are not the vault's, even when they are the same notes.
#[test]
fn a_linked_folder_on_the_way_is_refused_before_it_is_read() {
    for linked in ["ai-history", "ai-history/chatgpt"] {
        let h = Home::new();
        h.init();
        let src = tempfile::tempdir().unwrap();
        let zip = chatgpt_zip(src.path());
        h.run(&["import", "chatgpt", zip.to_str().unwrap()]);
        let folder = h.vault.path().join(linked);
        let outside = src.path().join("outside");
        fs::rename(&folder, &outside).unwrap();
        link_dir(&outside, &folder);
        let before = snapshot(&outside);
        let out = h
            .command()
            .args(["import", "chatgpt", zip.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(!out.status.success(), "{out:?}");
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(said.contains("is a link"), "{said}");
        assert_eq!(snapshot(&outside), before);
    }
}

/// An import can run for minutes, and another app may put a link on the way to the notes meanwhile.
#[test]
fn a_folder_swapped_for_a_link_during_an_import_is_not_read_through() {
    let h = Home::new();
    h.init();
    let src = tempfile::tempdir().unwrap();
    let zip = chatgpt_zip(src.path());
    h.run(&["import", "chatgpt", zip.to_str().unwrap()]);
    let folder = h.vault.path().join("ai-history");
    let outside = src.path().join("outside");
    let (child, waiting) = h.held(&["import", "chatgpt", zip.to_str().unwrap()]);
    fs::rename(&folder, &outside).unwrap();
    link_dir(&outside, &folder);
    fs::remove_file(&waiting).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("is a link"), "{said}");
}

/// A link may lead out of the vault, so what it leads to says nothing of the conversation.
#[cfg(unix)]
#[test]
fn a_link_named_as_a_later_part_is_not_read() {
    let h = Home::new();
    h.init();
    let src = tempfile::tempdir().unwrap();
    let zip = chatgpt_zip(src.path());
    h.run(&["import", "chatgpt", zip.to_str().unwrap()]);
    let part = second_part(&h);
    let first = part.with_file_name(
        part.file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .replace("-2.md", ".md"),
    );
    let outside = src.path().join("outside.md");
    fs::copy(&first, &outside).unwrap();
    fs::remove_file(&first).unwrap();
    std::os::unix::fs::symlink(&outside, &part).unwrap();
    let zip = undated_zip(src.path());
    let out = h.run(&["import", "chatgpt", zip.to_str().unwrap()]);
    assert!(out.contains("1 new"), "{out}");
}
