//! What a commercial caller writes carries its tier. The vault is a law firm's: `retainers/` is
//! floored at `commercial`, `suppliers/` is open. A note a Team seat captures about a retainer
//! lands in the open inbox, and a consumer tool must not find it there.

use std::fs;
use std::path::Path;
use std::process::{Output, Stdio};

use serde_json::json;

use super::Home;
use super::callers::{
    SUPPLIER, config_folder, firm, folder_of, said, search, seat, server_of, typed,
};
use super::daemon::until;
use super::mcp::Mcp;
use super::room_floor::{agy_prompt, follows, hold};
use super::slips::slips_room;

const MEMO: &str = "quokkamemo";
const POST: &str = "quokkapost";
const HOOKED: &str = "quokkahooked";

/// The firm, with a Team seat and a consumer seat pinned.
struct Seats {
    h: Home,
    commercial: String,
    consumer: String,
    _folders: [tempfile::TempDir; 2],
}

fn seats() -> Seats {
    let h = firm();
    let (hi, lo) = (config_folder("stamp-hi"), config_folder("stamp-lo"));
    let commercial = seat(&h, "commercial", hi.path());
    let consumer = seat(&h, "consumer", lo.path());
    Seats {
        h,
        commercial,
        consumer,
        _folders: [hi, lo],
    }
}

fn serving(h: &Home, id: &str) -> Mcp {
    server_of(h, id)
}

/// The stamps kept by a note's identity.
fn by_note(rows: &[(String, String, String)]) -> Vec<(String, String, String)> {
    rows.iter()
        .filter(|(_, kind, _)| kind == "note")
        .cloned()
        .collect()
}

/// Whether a tool that finds `word` names `path` among the notes.
fn finds(m: &mut Mcp, word: &str, path: &str) -> bool {
    search(m, word).contains(path)
}

/// What `search_my_brain` says of `word` with the room posts searched too.
fn search_rooms(m: &mut Mcp, word: &str) -> String {
    let (text, err) = m.text(
        "search_my_brain",
        json!({"query": word, "include_rooms": true}),
    );
    assert!(!err, "{text}");
    text
}

/// Every stamp the store holds: key, kind and tier, in key order.
fn stamps(h: &Home) -> Vec<(String, String, String)> {
    let store = rusqlite::Connection::open(h.store_db()).unwrap();
    let mut st = store
        .prepare("SELECT key, kind, tier FROM stamps ORDER BY key")
        .unwrap();
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// The path of the one file in `folder` of the vault, relative to it.
fn only_file(h: &Home, folder: &str) -> String {
    let mut names: Vec<String> = fs::read_dir(h.vault.path().join(folder))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".md"))
        .collect();
    assert_eq!(names.len(), 1, "{names:?}");
    format!("{folder}/{}", names.remove(0))
}

/// `brain args` as the tool behind `id` runs it: no terminal.
fn as_caller(h: &Home, id: &str, args: &[&str]) -> Output {
    h.command()
        .env("BRAIN_CALLER", id)
        .env("CLAUDE_CONFIG_DIR", folder_of(h, id))
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn captured(m: &mut Mcp, text: &str, title: &str) {
    let (told, err) = m.text("capture", json!({"text": text, "title": title}));
    assert!(!err, "{told}");
}

#[test]
fn a_note_and_a_post_written_by_the_commercial_caller_are_not_found_by_the_consumer() {
    let t = seats();
    let mut commercial = serving(&t.h, &t.commercial);
    let mut consumer = serving(&t.h, &t.consumer);
    captured(
        &mut commercial,
        &format!("Their {MEMO} fee was agreed on Monday."),
        "Fee memo",
    );
    let (told, err) = commercial.text(
        "room_post",
        json!({"text": format!("The {POST} fee was agreed on Monday.")}),
    );
    assert!(!err, "{told}");
    // Before the pass: the files are made and are the store's already, as paths.
    let rows = stamps(&t.h);
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert!(
        rows.iter()
            .all(|(_, kind, tier)| kind == "path" && tier == "commercial")
    );
    t.h.run(&["index"]);
    let note = only_file(&t.h, "0-inbox");
    // The positive controls: the commercial caller and the person find both.
    assert!(finds(&mut commercial, MEMO, &note));
    let told = search_rooms(&mut commercial, POST);
    assert!(told.contains("rooms/"), "{told}");
    assert!(t.h.run(&["search", MEMO, "--json"]).contains(&note));
    assert!(
        t.h.run(&["search", POST, "--rooms", "--json"])
            .contains("rooms/")
    );
    // The consumer finds neither, by word or by title.
    for word in [MEMO, POST, "Fee memo"] {
        let told = search_rooms(&mut consumer, word);
        assert!(
            !told.contains("0-inbox") && !told.contains("rooms/") && !told.contains(MEMO),
            "{word}: {told}"
        );
    }
    // The open note still answers it, so the filter is the stamp's and not a broken search.
    assert!(finds(&mut consumer, SUPPLIER, "suppliers/roses.md"));
    // The pass gave each note an identity, and the stamp is on it, and still on its path.
    let rows = stamps(&t.h);
    assert_eq!(rows.len(), 4, "{rows:?}");
    assert_eq!(by_note(&rows).len(), 2, "{rows:?}");
    assert!(rows.iter().all(|(_, _, tier)| tier == "commercial"));
}

#[test]
fn a_consumers_writes_carry_no_stamp() {
    let t = seats();
    let mut consumer = serving(&t.h, &t.consumer);
    captured(
        &mut consumer,
        &format!("The {MEMO} order is for Friday."),
        "Order",
    );
    let (told, err) = consumer.text(
        "room_post",
        json!({"text": format!("The {POST} order is for Friday.")}),
    );
    assert!(!err, "{told}");
    // Nor does the person at a terminal, or a caller brain cannot place.
    t.h.run(&["add", "The person's note", "--title", "Own"]);
    let out =
        t.h.command()
            .args(["add", "A pipe's note", "--title", "Pipe"])
            .stdin(Stdio::null())
            .output()
            .unwrap();
    assert!(out.status.success(), "{}", said(&out));
    assert!(stamps(&t.h).is_empty(), "{:?}", stamps(&t.h));
    t.h.run(&["index"]);
    assert!(stamps(&t.h).is_empty(), "{:?}", stamps(&t.h));
    // What the consumer wrote is found by the consumer.
    assert!(finds(&mut consumer, MEMO, "0-inbox"));
}

#[test]
fn editing_the_note_changes_no_stamp() {
    let t = seats();
    let mut commercial = serving(&t.h, &t.commercial);
    captured(
        &mut commercial,
        &format!("The {MEMO} fee was agreed."),
        "Fee memo",
    );
    t.h.run(&["index"]);
    let note = only_file(&t.h, "0-inbox");
    let before = stamps(&t.h);
    assert_eq!(by_note(&before).len(), 1, "{before:?}");
    // The person edits it, with another word and no mention of any tier.
    let path = t.h.vault.path().join(&note);
    let text = fs::read_to_string(&path).unwrap();
    fs::write(&path, text.replace(MEMO, "quokkaedited")).unwrap();
    t.h.run(&["index"]);
    assert_eq!(stamps(&t.h), before);
    let mut consumer = serving(&t.h, &t.consumer);
    assert!(!search(&mut consumer, "quokkaedited").contains("0-inbox"));
    assert!(finds(&mut commercial, "quokkaedited", &note));
}

#[test]
fn a_rename_keeps_the_stamp() {
    let t = seats();
    let mut commercial = serving(&t.h, &t.commercial);
    captured(
        &mut commercial,
        &format!("The {MEMO} fee was agreed."),
        "Fee memo",
    );
    t.h.run(&["index"]);
    let note = only_file(&t.h, "0-inbox");
    let before = by_note(&stamps(&t.h));
    let mut consumer = serving(&t.h, &t.consumer);
    // Moved into an open folder and then into the floored one: the stamp goes with the note.
    let mut at = note;
    for to in ["suppliers/moved.md", "retainers/moved.md"] {
        fs::rename(t.h.vault.path().join(&at), t.h.vault.path().join(to)).unwrap();
        at = to.to_string();
        t.h.run(&["index"]);
        assert_eq!(by_note(&stamps(&t.h)), before, "after a move to {to}");
        assert!(!search(&mut consumer, MEMO).contains("moved.md"), "{to}");
        assert!(finds(&mut commercial, MEMO, to), "{to}");
        assert!(t.h.run(&["search", MEMO, "--json"]).contains(to), "{to}");
    }
}

/// A trigger that refuses to take a stamp: a write that made its file first would have a file and
/// no stamp, and one that stamps first has neither.
fn refuse_stamps(h: &Home) {
    rusqlite::Connection::open(h.store_db())
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER no_stamps BEFORE INSERT ON stamps
             BEGIN SELECT RAISE(ABORT, 'no stamps today'); END;",
        )
        .unwrap();
}

fn md_files(root: &Path) -> Vec<String> {
    fn walk(dir: &Path, out: &mut Vec<String>) {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|e| e == "md") {
                out.push(path.to_string_lossy().into_owned());
            }
        }
    }
    let mut out = Vec::new();
    walk(root, &mut out);
    out
}

#[test]
fn the_stamp_is_written_before_the_file_exists() {
    let t = seats();
    let before = md_files(t.h.vault.path());
    refuse_stamps(&t.h);
    // The tool, the command and the room post: each fails and leaves no file.
    let mut commercial = serving(&t.h, &t.commercial);
    let (told, err) = commercial.text("capture", json!({"text": "a memo", "title": "Memo"}));
    assert!(err, "{told}");
    let (told, err) = commercial.text("room_post", json!({"text": "a post"}));
    assert!(err, "{told}");
    for args in [
        vec!["add", "a memo", "--title", "Memo"],
        vec!["room", "post", "a post"],
        vec!["correct", "retainers/fees.md", "no longer true"],
    ] {
        let out = as_caller(&t.h, &t.commercial, &args);
        assert!(!out.status.success(), "{args:?}: {}", said(&out));
    }
    assert_eq!(md_files(t.h.vault.path()), before);
    // A consumer writes no stamp, so the same trigger stops nothing it does.
    let out = as_caller(&t.h, &t.consumer, &["add", "a memo", "--title", "Memo"]);
    assert!(out.status.success(), "{}", said(&out));
}

#[cfg(unix)]
#[test]
fn a_stamp_for_a_file_that_could_not_be_made_is_taken_back() {
    let t = seats();
    // The first name the capture would take is a link, which brain never writes through: the
    // write fails after the stamp was taken, and no stamp stays for a path that holds no note.
    let inbox = t.h.vault.path().join("0-inbox");
    fs::create_dir_all(&inbox).unwrap();
    std::os::unix::fs::symlink("nowhere.md", inbox.join("fee-memo.md")).unwrap();
    let mut commercial = serving(&t.h, &t.commercial);
    let (told, err) = commercial.text("capture", json!({"text": "a fee", "title": "Fee memo"}));
    assert!(err, "{told}");
    assert!(stamps(&t.h).is_empty(), "{:?}", stamps(&t.h));
    // A stamp that was there before the write is not the write's to take back.
    rusqlite::Connection::open(t.h.store_db())
        .unwrap()
        .execute(
            "INSERT INTO stamps(key, kind, tier) VALUES ('0-inbox/fee-memo.md', 'path', 'owner')",
            [],
        )
        .unwrap();
    let (told, err) = commercial.text("capture", json!({"text": "a fee", "title": "Fee memo"}));
    assert!(err, "{told}");
    assert_eq!(
        stamps(&t.h),
        [("0-inbox/fee-memo.md".into(), "path".into(), "owner".into())]
    );
}

#[test]
fn the_name_of_a_note_that_is_there_is_never_stamped_by_a_write_that_was_refused_it() {
    let t = seats();
    // An open note at the name the capture would take: it is not the caller's, so it is never
    // stamped, not even for the moment before the write finds it taken.
    t.h.put(
        "0-inbox/fee-memo.md",
        "---\nowner: riley\n---\n# Fee memo\n\nThe open words.\n",
    );
    rusqlite::Connection::open(t.h.store_db())
        .unwrap()
        .execute_batch(
            "CREATE TABLE tried(key TEXT);
             CREATE TRIGGER tried_stamps AFTER INSERT ON stamps
             BEGIN INSERT INTO tried(key) VALUES (new.key); END;",
        )
        .unwrap();
    let mut commercial = serving(&t.h, &t.commercial);
    captured(&mut commercial, &format!("The {MEMO} fee."), "Fee memo");
    let tried: Vec<String> = {
        let store = rusqlite::Connection::open(t.h.store_db()).unwrap();
        let mut st = store.prepare("SELECT key FROM tried").unwrap();
        st.query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert_eq!(tried, ["0-inbox/fee-memo-1.md"]);
    let rows = stamps(&t.h);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].0, "0-inbox/fee-memo-1.md");
}

/// A `Write` payload for `path`, as Claude Code's hook is given it.
fn written(path: &Path) -> String {
    json!({
        "tool_name": "Write",
        "tool_input": { "file_path": path },
        "tool_response": { "type": "create", "originalFile": null, "structuredPatch": [] },
    })
    .to_string()
}

fn hook(h: &Home, id: &str, payload: &str) {
    let out = h
        .brain()
        .env("CLAUDE_CONFIG_DIR", folder_of(h, id))
        .args(["hook", "post-write", "--caller", id])
        .write_stdin(payload.to_string())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
}

#[test]
fn a_file_a_commercial_tool_saves_is_stamped_by_its_hook_after_the_save_and_only_in_the_vault() {
    let t = seats();
    let body = |word: &str| format!("---\nowner: riley\n---\n# Hooked\n\nThe {word} fee.\n");
    // A file saved in the vault, with the hook of each seat, and one outside it.
    t.h.put("suppliers/by-commercial.md", &body(HOOKED));
    t.h.put("suppliers/by-consumer.md", &body("quokkalow"));
    t.h.put(".hidden/not-a-note.md", &body("quokkahidden"));
    let elsewhere = tempfile::tempdir().unwrap();
    fs::write(elsewhere.path().join("outside.md"), body("quokkaout")).unwrap();
    let vault = t.h.vault.path();
    hook(
        &t.h,
        &t.commercial,
        &written(&vault.join("suppliers/by-commercial.md")),
    );
    hook(
        &t.h,
        &t.consumer,
        &written(&vault.join("suppliers/by-consumer.md")),
    );
    hook(
        &t.h,
        &t.commercial,
        &written(&vault.join(".hidden/not-a-note.md")),
    );
    hook(
        &t.h,
        &t.commercial,
        &written(&elsewhere.path().join("outside.md")),
    );
    // Only the commercial seat's own save in the vault is stamped, and by path: no pass yet.
    assert_eq!(
        stamps(&t.h),
        [(
            "suppliers/by-commercial.md".into(),
            "path".into(),
            "commercial".into()
        )]
    );
    t.h.run(&["index"]);
    let mut consumer = serving(&t.h, &t.consumer);
    let mut commercial = serving(&t.h, &t.commercial);
    assert!(!search(&mut consumer, HOOKED).contains("by-commercial"));
    assert!(finds(&mut commercial, HOOKED, "suppliers/by-commercial.md"));
    assert!(finds(
        &mut consumer,
        "quokkalow",
        "suppliers/by-consumer.md"
    ));
    // An edit of a note the index knows is stamped by its identity at once, before any pass.
    let known = vault.join("suppliers/roses.md");
    fs::write(&known, body("quokkaedit")).unwrap();
    t.h.run(&["index"]);
    let edit = json!({
        "tool_name": "Edit",
        "tool_input": { "file_path": known },
        "tool_response": { "originalFile": "was", "structuredPatch": [] },
    })
    .to_string();
    hook(&t.h, &t.commercial, &edit);
    let rows = stamps(&t.h);
    assert_eq!(by_note(&rows).len(), 2, "{rows:?}");
    assert!(!search(&mut consumer, "quokkaedit").contains("roses.md"));
}

#[test]
fn a_correction_of_a_floored_note_by_a_commercial_caller_is_not_found_by_the_consumer() {
    let t = seats();
    let mut commercial = serving(&t.h, &t.commercial);
    let mut consumer = serving(&t.h, &t.consumer);
    // The tool: the correction carries the floored note's title and its own words.
    let (told, err) = commercial.text(
        "correct",
        json!({"target": "retainers/fees.md", "correction": "The quokkafirst fee is now annual."}),
    );
    assert!(!err, "{told}");
    // The command, as the same seat's shell runs it.
    let out = as_caller(
        &t.h,
        &t.commercial,
        &[
            "correct",
            "retainers/fees.md",
            "The quokkasecond fee is waived.",
        ],
    );
    assert!(out.status.success(), "{}", said(&out));
    t.h.run(&["index"]);
    let rows = stamps(&t.h);
    assert_eq!(by_note(&rows).len(), 2, "{rows:?}");
    assert!(rows.iter().all(|(_, _, tier)| tier == "commercial"));
    // The commercial caller and the person find them; the consumer finds neither the words nor
    // the title the floored note gave them.
    for word in ["quokkafirst", "quokkasecond"] {
        assert!(finds(&mut commercial, word, "0-inbox/"), "{word}");
        assert!(t.h.run(&["search", word, "--json"]).contains("0-inbox/"));
        let told = search(&mut consumer, word);
        assert!(!told.contains("0-inbox") && !told.contains(word), "{told}");
    }
    let told = search(&mut consumer, "Fees");
    assert!(
        !told.contains("0-inbox") && !told.contains("retainers"),
        "{told}"
    );
    // The person's own correction at a terminal is the person's, and is no stamped one.
    t.h.run(&[
        "correct",
        "retainers/fees.md",
        "The quokkathird fee is waived.",
    ]);
    assert_eq!(by_note(&stamps(&t.h)).len(), 2);
}

#[test]
fn a_commercial_answer_is_copied_only_to_a_room_no_lower_than_its_stamp() {
    let t = seats();
    // bo reads its own lane room, which is open, and asks ana in ana's.
    t.h.run(&["room", "post", "Hello.", "--room", "lane-bo", "--as", "bo"]);
    t.h.run(&[
        "room",
        "post",
        "For ana: the matter is open.",
        "--room",
        "lane-ana",
        "--as",
        "bo",
    ]);
    let reply = |m: &mut Mcp, text: &str| {
        m.text(
            "room_post",
            json!({"room": "lane-ana", "as": "ana", "text": text}),
        )
        .0
    };
    // The positive control: a consumer's answer goes to bo's open room.
    let mut consumer = serving(&t.h, &t.consumer);
    let told = reply(&mut consumer, "Yes, I will take it.");
    assert!(told.contains("Copied to lane-bo"), "{told}");
    // A commercial answer is read as at least commercial, so it is not copied into a room open to
    // a consumer reader, and nothing of it is told of that room.
    let mut commercial = serving(&t.h, &t.commercial);
    let told = reply(&mut commercial, "The quokkaanswer is on file.");
    assert!(
        !told.contains("lane-bo") && !told.contains("Copied"),
        "{told}"
    );
    let lane = fs::read_dir(t.h.vault.path().join("rooms/lane-bo"))
        .unwrap()
        .count();
    // bo's hello and the consumer's copy.
    assert_eq!(lane, 2);
    // Where it was posted it is stamped.
    assert_eq!(stamps(&t.h).len(), 1);
    // Into a room floored at its tier it is copied, and the copy is stamped too.
    let mut set = t.h.command();
    set.args(["floor", "set", "rooms/lane-bo", "--min-tier", "commercial"]);
    let out = typed(set, "yes rooms/lane-bo\n");
    assert!(out.status.success(), "{}", said(&out));
    let told = reply(&mut commercial, "The quokkasecond answer is on file.");
    assert!(told.contains("Copied to lane-bo"), "{told}");
    assert_eq!(stamps(&t.h).len(), 3, "{:?}", stamps(&t.h));
}

/// An Antigravity `write_file` payload as its post tool hook is given it.
fn agy_written(path: &Path) -> String {
    json!({
        "conversationId": "c0ffee00-0000-4000-8000-000000000001",
        "hookEventName": "PostToolUse",
        "error": "",
        "toolCall": {"name": "write_file",
            "args": {"Path": path, "Content": "x", "Append": false}},
    })
    .to_string()
}

#[test]
fn an_antigravity_save_by_a_commercial_seat_is_stamped_too() {
    let t = seats();
    let body = format!("---\nowner: riley\n---\n# Agy\n\nThe {HOOKED} fee.\n");
    t.h.put("suppliers/agy-hi.md", &body);
    t.h.put("suppliers/agy-lo.md", &body);
    for (id, rel) in [
        (&t.commercial, "suppliers/agy-hi.md"),
        (&t.consumer, "suppliers/agy-lo.md"),
    ] {
        let out =
            t.h.brain()
                .env("CLAUDE_CONFIG_DIR", folder_of(&t.h, id))
                .args([
                    "hook",
                    "--door",
                    "antigravity",
                    "--caller",
                    id,
                    "post-write",
                ])
                .write_stdin(agy_written(&t.h.vault.path().join(rel)))
                .output()
                .unwrap();
        assert_eq!(out.status.code(), Some(0), "{out:?}");
    }
    assert_eq!(
        stamps(&t.h),
        [(
            "suppliers/agy-hi.md".into(),
            "path".into(),
            "commercial".into()
        )]
    );
}

/// What every room door says to the seat `id`, each through a reader of its own, so none takes a
/// post from another: the MCP read, new, list and join, the command's read, new, list and watch,
/// and the Antigravity prompt hook of a conversation that follows the room.
fn room_doors(t: &Seats, m: &mut Mcp, id: &str, round: &str) -> Vec<(&'static str, String)> {
    let reader = |door: &str| format!("{door}-{round}");
    let tool = |m: &mut Mcp, name: &str, args: serde_json::Value| {
        let (text, err) = m.text(name, args);
        assert!(!err, "{name}: {text}");
        text
    };
    let command = |args: &[&str]| {
        let out = as_caller(&t.h, id, args);
        assert!(out.status.success(), "{args:?}: {}", said(&out));
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let conversation = format!("conv-{round}");
    let name = reader("hook");
    follows(&t.h, &conversation, Some(id), &[("squads", &name)]);
    hold(&t.h, "squads", &name, &conversation);
    vec![
        ("room_read", tool(m, "room_read", json!({"room": "squads"}))),
        (
            "room_new",
            tool(
                m,
                "room_new",
                json!({"room": "squads", "as": reader("new")}),
            ),
        ),
        ("room_list", tool(m, "room_list", json!({}))),
        (
            "room_join",
            tool(
                m,
                "room_join",
                json!({"room": "squads", "as": reader("join")}),
            ),
        ),
        ("room read", command(&["room", "read", "--room", "squads"])),
        (
            "room new",
            command(&["room", "new", "--room", "squads", "--as", &reader("cli")]),
        ),
        ("room list", command(&["room", "list"])),
        (
            "room watch",
            command(&[
                "room",
                "watch",
                "--room",
                "squads",
                "--as",
                &reader("watch"),
                "--once",
            ]),
        ),
        (
            "room watch --peek",
            command(&[
                "room",
                "watch",
                "--room",
                "squads",
                "--as",
                &reader("peek"),
                "--peek",
                "--once",
            ]),
        ),
        ("prompt hook", agy_prompt(&t.h, id, &conversation)),
    ]
}

#[test]
fn a_commercial_post_is_in_no_room_read_of_the_consumer() {
    let t = seats();
    // An older open post, so every door has something it may say and a newest time to get wrong.
    t.h.run(&[
        "--now",
        "2026-12-01T00:00:00Z",
        "room",
        "post",
        "Nothing to report.",
    ]);
    let mut commercial = serving(&t.h, &t.commercial);
    let mut consumer = serving(&t.h, &t.consumer);
    let (told, err) = commercial.text("room_post", json!({"text": format!("The {POST} fee.")}));
    assert!(!err, "{told}");
    // By the path stamp before any pass, by what the pass made of it after, and by the note's
    // identity alone.
    for round in ["unindexed", "indexed", "identity"] {
        if round == "indexed" {
            t.h.run(&["index"]);
        }
        if round == "identity" {
            rusqlite::Connection::open(t.h.store_db())
                .unwrap()
                .execute("DELETE FROM stamps WHERE kind = 'path'", [])
                .unwrap();
        }
        for (door, told) in room_doors(&t, &mut consumer, &t.consumer, &format!("lo-{round}")) {
            assert!(!told.contains(POST), "{round} {door}: {told}");
            if door.ends_with("list") {
                assert!(
                    told.contains("2026-12-01T00:00:00Z") && !told.contains("2 posts"),
                    "{round} {door}: {told}"
                );
            } else {
                assert!(
                    told.contains("Nothing to report."),
                    "{round} {door}: {told}"
                );
            }
        }
        for (door, told) in room_doors(&t, &mut commercial, &t.commercial, &format!("hi-{round}")) {
            if door.ends_with("list") {
                assert!(told.contains('2'), "{round} {door}: {told}");
                assert!(
                    !told.contains("2026-12-01T00:00:00Z"),
                    "{round} {door}: {told}"
                );
            } else {
                assert!(told.contains(POST), "{round} {door}: {told}");
            }
        }
    }
    // Nor is it a post the consumer can name.
    let id = stamped_post_id(&t.h);
    let (told, err) = consumer.text(
        "report_slip",
        json!({"room": "squads", "post": id, "owes": "ana"}),
    );
    assert!(err && told.contains("no post"), "{told}");
    let (told, err) = commercial.text(
        "report_slip",
        json!({"room": "squads", "post": id, "owes": "ana"}),
    );
    assert!(!err, "{told}");
}

/// The id of the post in squads that holds the commercial words.
fn stamped_post_id(h: &Home) -> String {
    let text = md_files(&h.vault.path().join("rooms/squads"))
        .iter()
        .map(|p| fs::read_to_string(p).unwrap())
        .find(|t| t.contains(POST))
        .unwrap();
    let line = text.lines().find_map(|l| l.strip_prefix("id: ")).unwrap();
    line.trim_matches('"').to_string()
}

/// Every post under `rooms/`, as text.
fn room_texts(h: &Home) -> Vec<String> {
    md_files(&h.vault.path().join("rooms"))
        .iter()
        .map(|p| fs::read_to_string(p).unwrap())
        .collect()
}

#[test]
fn a_slip_about_a_stamped_post_writes_nothing_into_an_open_room() {
    let t = seats();
    let title = "quokkatitle";
    slips_room(&t.h, "slips-inbox");
    let at = |now: &str, args: &[&str]| t.h.run(&[["--now", now].as_slice(), args].concat());
    let tick = |now: &str| at(now, &["unread-asks", "tick"]).trim().to_string();
    tick("2026-12-06T04:00:00Z");
    // ana reads lane-ana, and the commercial seat asks her in lane-bo, which she does not read.
    at(
        "2026-12-06T04:30:00Z",
        &["room", "post", "up", "--room", "lane-ana", "--as", "ana"],
    );
    at(
        "2026-12-06T04:31:00Z",
        &["room", "new", "--room", "lane-ana", "--as", "ana"],
    );
    let out = as_caller(
        &t.h,
        &t.commercial,
        &[
            "--now",
            "2026-12-06T05:00:00Z",
            "room",
            "post",
            &format!("For ana: the {title} retainer is due."),
            "--room",
            "lane-bo",
            "--as",
            "bo",
        ],
    );
    assert!(out.status.success(), "{}", said(&out));
    assert_eq!(tick("2026-12-06T18:00:00Z"), "0 unread asks posted");
    let holding = |h: &Home| room_texts(h).iter().filter(|p| p.contains(title)).count();
    assert_eq!(holding(&t.h), 1, "{:?}", room_texts(&t.h));
    // Held by the note's identity too, once the index knows it and no stamp names its path.
    t.h.run(&["index"]);
    rusqlite::Connection::open(t.h.store_db())
        .unwrap()
        .execute("DELETE FROM stamps WHERE kind = 'path'", [])
        .unwrap();
    assert_eq!(tick("2026-12-06T18:00:30Z"), "0 unread asks posted");
    assert_eq!(holding(&t.h), 1, "{:?}", room_texts(&t.h));
    // Held, not dropped: once the slips room is one the post's tier reads, it is written there,
    // and it is read as the post is, since it quotes it.
    at(
        "2026-12-06T18:01:00Z",
        &["room", "post", "up", "--room", "slips-inbox"],
    );
    let mut set = t.h.command();
    set.args([
        "floor",
        "set",
        "rooms/slips-inbox",
        "--min-tier",
        "commercial",
    ]);
    let out = typed(set, "yes rooms/slips-inbox\n");
    assert!(out.status.success(), "{}", said(&out));
    assert_eq!(tick("2026-12-06T18:10:00Z"), "1 unread ask posted");
    assert_eq!(holding(&t.h), 2, "{:?}", room_texts(&t.h));
    let slips: Vec<_> = stamps(&t.h)
        .into_iter()
        .filter(|(key, _, _)| key.starts_with("rooms/slips-inbox/"))
        .collect();
    assert_eq!(slips.len(), 1, "{:?}", stamps(&t.h));
    assert_eq!(slips[0].2, "commercial");
}

#[test]
fn a_commercial_save_at_the_name_of_a_moved_note_is_not_found_by_the_consumer() {
    let t = seats();
    let note = |word: &str| format!("---\nowner: riley\n---\n# Swap\n\nThe {word} order.\n");
    let vault = t.h.vault.path();
    t.h.put("suppliers/swap.md", &note("quokkaold"));
    t.h.run(&["index"]);
    // The person renames it and, before any pass, a commercial tool saves a new file at the name.
    fs::rename(
        vault.join("suppliers/swap.md"),
        vault.join("suppliers/swap-old.md"),
    )
    .unwrap();
    t.h.put("suppliers/swap.md", &note(HOOKED));
    hook(
        &t.h,
        &t.commercial,
        &written(&vault.join("suppliers/swap.md")),
    );
    let mut consumer = serving(&t.h, &t.consumer);
    assert!(!search(&mut consumer, "quokkaold").contains("suppliers/swap.md"));
    t.h.run(&["index"]);
    assert!(!search(&mut consumer, HOOKED).contains("suppliers/swap.md"));
    let mut commercial = serving(&t.h, &t.commercial);
    assert!(finds(&mut commercial, HOOKED, "suppliers/swap.md"));
}

#[test]
fn a_commercial_save_in_the_memory_folder_is_stamped() {
    let t = seats();
    let body = |word: &str| format!("---\nowner: riley\n---\n# Probe\n\nThe {word} fee.\n");
    let vault = t.h.vault.path();
    let (claude, agy) = ("working-memory/proj/probe.md", "working-memory/proj/agy.md");
    t.h.put(claude, &body("quokkaclaude"));
    t.h.put(agy, &body("quokkaagy"));
    hook(&t.h, &t.commercial, &written(&vault.join(claude)));
    let out =
        t.h.brain()
            .env("CLAUDE_CONFIG_DIR", folder_of(&t.h, &t.commercial))
            .args(["hook", "--door", "antigravity", "--caller", &t.commercial])
            .arg("post-write")
            .write_stdin(agy_written(&vault.join(agy)))
            .output()
            .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let want = |path: &str| (path.to_string(), "path".into(), "commercial".into());
    assert_eq!(stamps(&t.h), [want(agy), want(claude)]);
    t.h.run(&["index"]);
    let mut consumer = serving(&t.h, &t.consumer);
    let mut commercial = serving(&t.h, &t.commercial);
    for (word, path) in [("quokkaclaude", claude), ("quokkaagy", agy)] {
        assert!(!search(&mut consumer, word).contains(path), "{path}");
        assert!(finds(&mut commercial, word, path), "{path}");
    }
}

#[test]
fn a_lost_race_for_a_name_keeps_the_stamp() {
    let t = seats();
    let gate = t.h.home.path().join("gate");
    fs::write(&gate, "").unwrap();
    let waiting = gate.with_extension("waiting");
    let writing =
        t.h.command()
            .env("BRAIN_CALLER", &t.commercial)
            .env("CLAUDE_CONFIG_DIR", folder_of(&t.h, &t.commercial))
            .env("BRAIN_TEST_STAMPED_GATE", &gate)
            .args(["add", "The second writer's words.", "--title", "Fee memo"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
    until("the stamped write", || waiting.exists(), String::new);
    // It has stamped the name and not yet made the file: another writer of its kind, which found
    // the stamp there, makes the file first.
    t.h.put("0-inbox/fee-memo.md", "The first writer's words.\n");
    fs::remove_file(&waiting).unwrap();
    let out = writing.wait_with_output().unwrap();
    assert!(out.status.success(), "{}", said(&out));
    let names: Vec<_> = stamps(&t.h).into_iter().map(|(key, _, _)| key).collect();
    assert_eq!(names, ["0-inbox/fee-memo-1.md", "0-inbox/fee-memo.md"]);
}

#[test]
fn a_save_made_while_the_store_cannot_be_asked_is_stamped_by_the_next_pass() {
    let t = seats();
    let body = |word: &str| format!("---\nowner: riley\n---\n# Late\n\nThe {word} fee.\n");
    let vault = t.h.vault.path();
    let (hi, lo) = ("suppliers/late-hi.md", "suppliers/late-lo.md");
    t.h.put(hi, &body(HOOKED));
    t.h.put(lo, &body("quokkalow"));
    let agy = "suppliers/late-agy.md";
    t.h.put(agy, &body("quokkaagy"));
    // As while an upgrade has the store: brain cannot say who is asking, or record anything.
    let data = t.h.home.path().join("data");
    fs::rename(data.join("brain.made"), data.join("aside")).unwrap();
    hook(&t.h, &t.commercial, &written(&vault.join(hi)));
    hook(&t.h, &t.consumer, &written(&vault.join(lo)));
    let out =
        t.h.brain()
            .env("CLAUDE_CONFIG_DIR", folder_of(&t.h, &t.commercial))
            .args(["hook", "--door", "antigravity", "--caller", &t.commercial])
            .arg("post-write")
            .write_stdin(agy_written(&vault.join(agy)))
            .output()
            .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    fs::rename(data.join("aside"), data.join("brain.made")).unwrap();
    assert!(stamps(&t.h).is_empty(), "{:?}", stamps(&t.h));
    // Another hook's write still under way, which the pass leaves to it.
    let under_way = data.join("stamps-owed/.brain-under-way");
    fs::create_dir_all(data.join("stamps-owed")).unwrap();
    fs::write(&under_way, "half").unwrap();
    // One that cannot be read stops no pass.
    let unreadable = data.join("stamps-owed/unreadable");
    fs::create_dir(&unreadable).unwrap();
    t.h.run(&["index"]);
    let mut consumer = serving(&t.h, &t.consumer);
    let mut commercial = serving(&t.h, &t.commercial);
    assert!(!search(&mut consumer, HOOKED).contains(hi));
    assert!(finds(&mut commercial, HOOKED, hi));
    assert!(!search(&mut consumer, "quokkaagy").contains(agy));
    // What the consumer saved is its own, and carries none.
    assert!(finds(&mut consumer, "quokkalow", lo));
    let rows = stamps(&t.h);
    assert_eq!(rows.len(), 4, "{rows:?}");
    let paths: Vec<_> = rows.iter().filter(|(_, kind, _)| kind == "path").collect();
    assert_eq!(paths.len(), 2, "{rows:?}");
    assert!(
        paths.iter().all(|(key, _, _)| key == hi || key == agy),
        "{rows:?}"
    );
    // Settled once, and only what was whole and could be read.
    let mut left: Vec<_> = fs::read_dir(data.join("stamps-owed"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    left.sort();
    assert_eq!(left, [under_way, unreadable]);
}

#[test]
fn a_consumers_answer_is_not_copied_to_an_asker_whose_ask_it_may_not_read() {
    let t = seats();
    for lane in ["bo", "cy"] {
        let room = format!("lane-{lane}");
        t.h.run(&["room", "post", "Hello.", "--room", &room, "--as", lane]);
    }
    // cy asks ana in the open; bo asks through the commercial seat, so its ask is stamped.
    t.h.run(&[
        "room",
        "post",
        "For ana: the order is open.",
        "--room",
        "lane-ana",
        "--as",
        "cy",
    ]);
    let post = |m: &mut Mcp, who: &str, text: &str| {
        let args = json!({"room": "lane-ana", "as": who, "text": text});
        let (told, err) = m.text("room_post", args);
        assert!(!err, "{told}");
        told
    };
    post(
        &mut serving(&t.h, &t.commercial),
        "bo",
        "For ana: the fee is due.",
    );
    // An answer that names nobody goes to whoever asked: only those the consumer can see asked.
    let told = post(&mut serving(&t.h, &t.consumer), "ana", "Noted.");
    assert!(
        told.contains("Copied to lane-cy") && !told.contains("lane-bo"),
        "{told}"
    );
}
