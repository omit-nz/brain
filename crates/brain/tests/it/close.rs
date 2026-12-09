//! Open and done: what `close` records of a note, and that it writes no file.

use std::fs;

use serde_json::json;

use super::mcp::{Mcp, indexed};
use super::{Home, changed_at};

const NOTE: &str = "3-permanent/fence.md";
const TEXT: &str = "---\nowner: robin\n---\nthe quote for the fence\n";

/// The status the record holds for the note at `rel`.
fn status(h: &Home, rel: &str) -> Option<String> {
    rusqlite::Connection::open(h.store_db())
        .unwrap()
        .query_row(
            "SELECT status FROM notes WHERE path = ?1 AND here = 1",
            [rel],
            |r| r.get(0),
        )
        .unwrap()
}

#[test]
fn close_writes_no_file() {
    let h = indexed(&[(NOTE, TEXT)]);
    let at = changed_at(&h.vault.path().join(NOTE));
    let (said, err) = Mcp::start(&h).text("close", json!({ "target": NOTE }));
    assert!(!err, "{said}");
    assert!(said.starts_with("Marked done: <note "), "{said}");
    assert!(said.ends_with(". The file is unchanged."), "{said}");
    assert_eq!(fs::read_to_string(h.vault.path().join(NOTE)).unwrap(), TEXT);
    assert_eq!(changed_at(&h.vault.path().join(NOTE)), at);
    assert_eq!(status(&h, NOTE).as_deref(), Some("done"));
}

#[test]
fn close_works_on_a_note_brain_did_not_make() {
    let h = indexed(&[("theirs.md", "a note of their own\n")]);
    assert_eq!(h.run(&["close", "theirs.md"]), "done: theirs.md\n");
    assert_eq!(status(&h, "theirs.md").as_deref(), Some("done"));
}

#[test]
fn close_with_open_reopens() {
    let h = indexed(&[(NOTE, TEXT)]);
    h.run(&["close", NOTE]);
    assert_eq!(h.run(&["close", NOTE, "--open"]), format!("open: {NOTE}\n"));
    assert_eq!(status(&h, NOTE).as_deref(), Some("open"));
    let (said, err) = Mcp::start(&h).text("close", json!({ "target": NOTE, "status": "done" }));
    assert!(!err && said.starts_with("Marked done: "), "{said}");
    let (said, err) = Mcp::start(&h).text("close", json!({ "target": NOTE, "status": "open" }));
    assert!(!err && said.starts_with("Marked open: "), "{said}");
    assert_eq!(status(&h, NOTE).as_deref(), Some("open"));
    let (said, err) = Mcp::start(&h).text("close", json!({ "target": NOTE, "status": "later" }));
    assert!(err && said.contains("later"), "{said}");
    assert_eq!(status(&h, NOTE).as_deref(), Some("open"));
}

#[test]
fn close_follows_a_rename() {
    let h = indexed(&[(NOTE, TEXT)]);
    h.run(&["close", NOTE]);
    fs::rename(
        h.vault.path().join(NOTE),
        h.vault.path().join("3-permanent/gate.md"),
    )
    .unwrap();
    h.run(&["index"]);
    assert_eq!(status(&h, "3-permanent/gate.md").as_deref(), Some("done"));
}

#[test]
fn close_of_an_unknown_note_is_refused() {
    let h = indexed(&[(NOTE, TEXT)]);
    let out = h.brain().args(["close", "nope.md"]).output().unwrap();
    assert!(!out.status.success());
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("no note is nope.md"), "{said}");
}

#[test]
fn a_status_line_written_later_wins() {
    let h = indexed(&[(NOTE, TEXT)]);
    h.run(&["close", NOTE]);
    h.put(
        NOTE,
        "---\nowner: robin\nstatus: open\n---\nthe quote for the fence\n",
    );
    h.run(&["index"]);
    assert_eq!(status(&h, NOTE).as_deref(), Some("open"));
}

#[test]
fn close_after_an_unread_status_line_wins() {
    let h = indexed(&[(NOTE, TEXT)]);
    h.put(
        NOTE,
        "---\nowner: robin\nstatus: open\n---\nthe quote for the fence\n",
    );
    let _held = brain_platform::fs::Lock::try_acquire(
        &h.home
            .path()
            .join("data")
            .join(brain_index::files::WRITER_LOCK),
    )
    .unwrap()
    .unwrap();
    let out = h
        .brain()
        .env("BRAIN_TEST_SAVE_WAIT_MS", "50")
        .args(["close", NOTE])
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{said}");
    assert!(
        said.contains("has not read the latest changes to"),
        "{said}"
    );
    assert_eq!(status(&h, NOTE), None);
}

#[test]
fn the_close_tool_asks_first() {
    let h = indexed(&[]);
    let r = Mcp::start(&h).request("tools/list", json!({}));
    let close = r["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "close")
        .cloned()
        .expect("a close tool");
    assert_eq!(
        close["description"],
        "Mark a note done, or open again. Ask the person one plain question first; call it only when they say yes."
    );
}

/// What overtakes the hit at `path` in a search for `text`.
fn overtaken(h: &Home, text: &str, path: &str) -> Option<String> {
    let out = h.json(&["search", text, "--json"]);
    let hit = out["hits"]
        .as_array()
        .unwrap()
        .iter()
        .find(|hit| hit["path"] == path)
        .unwrap_or_else(|| panic!("{path} not found: {out}"))
        .clone();
    hit["overtaken_by"].as_str().map(String::from)
}

#[test]
fn link_writes_no_file() {
    let h = indexed(&[("a.md", "gate one\n"), ("b.md", "gate two\n")]);
    let at = [
        changed_at(&h.vault.path().join("a.md")),
        changed_at(&h.vault.path().join("b.md")),
    ];
    let (said, err) = Mcp::start(&h).text(
        "link",
        json!({ "from": "b.md", "kind": "supersedes", "to": "a.md" }),
    );
    assert!(!err, "{said}");
    assert!(said.starts_with("Linked: <note "), "{said}");
    assert!(said.contains(" supersedes <note "), "{said}");
    assert!(said.ends_with(". The files are unchanged."), "{said}");
    assert_eq!(
        fs::read_to_string(h.vault.path().join("a.md")).unwrap(),
        "gate one\n"
    );
    assert_eq!(
        fs::read_to_string(h.vault.path().join("b.md")).unwrap(),
        "gate two\n"
    );
    assert_eq!(
        at,
        [
            changed_at(&h.vault.path().join("a.md")),
            changed_at(&h.vault.path().join("b.md"))
        ]
    );
    assert_eq!(overtaken(&h, "gate", "a.md").as_deref(), Some("b.md"));
    let (said, err) = Mcp::start(&h).text(
        "link",
        json!({ "from": "b.md", "kind": "replaces", "to": "a.md" }),
    );
    assert!(err && said.contains("replaces"), "{said}");
}

#[test]
fn a_link_follows_a_rename() {
    let h = indexed(&[("a.md", "gate one\n"), ("b.md", "gate two\n")]);
    assert_eq!(
        h.run(&["link", "b.md", "corrects", "a.md"]),
        "linked: b.md corrects a.md\n"
    );
    fs::rename(h.vault.path().join("a.md"), h.vault.path().join("c.md")).unwrap();
    h.run(&["index"]);
    assert_eq!(overtaken(&h, "gate", "c.md").as_deref(), Some("b.md"));
}

/// A correction linked to a second note still marks the note its own line names.
#[test]
fn a_linked_correction_keeps_the_files_correction() {
    let h = indexed(&[
        ("a.md", "gate one\n"),
        ("b.md", "gate two\n"),
        ("fix.md", "---\ncorrects: a.md\n---\ngate three\n"),
    ]);
    h.run(&["link", "fix.md", "corrects", "b.md"]);
    assert_eq!(overtaken(&h, "gate", "a.md").as_deref(), Some("fix.md"));
    assert_eq!(overtaken(&h, "gate", "b.md").as_deref(), Some("fix.md"));
}

#[test]
fn the_link_tool_asks_first() {
    let h = indexed(&[]);
    let r = Mcp::start(&h).request("tools/list", json!({}));
    let link = r["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "link")
        .cloned()
        .expect("a link tool");
    assert_eq!(
        link["description"],
        "Record that one note repeats, corrects or replaces another. Ask the person one plain question first, naming both notes as you found them; call it when they say yes. When they say the newer note named in older_than does not replace the one marked, call it with supersedes and refuse, and brain stops placing that pair."
    );
}

/// link reads a file's `corrects:` line by the rule search does: any case, a path or an id.
#[test]
fn a_linked_correction_keeps_a_line_named_in_another_case() {
    let id = "019af0a2-6c1e-7a52-9d3b-3c5e2f1a4b7d";
    let h = indexed(&[
        ("a.md", "gate one\n"),
        ("b.md", "gate two\n"),
        ("c.md", &format!("---\nid: {id}\n---\ngate four\n")),
        ("fix.md", "---\ncorrects: A.md\n---\ngate three\n"),
        (
            "fix2.md",
            &format!("---\ncorrects: {}\n---\ngate five\n", id.to_uppercase()),
        ),
    ]);
    assert_eq!(overtaken(&h, "gate", "a.md").as_deref(), Some("fix.md"));
    assert_eq!(overtaken(&h, "gate", "c.md").as_deref(), Some("fix2.md"));
    h.run(&["link", "fix.md", "corrects", "b.md"]);
    h.run(&["link", "fix2.md", "corrects", "b.md"]);
    assert_eq!(overtaken(&h, "gate", "a.md").as_deref(), Some("fix.md"));
    assert_eq!(overtaken(&h, "gate", "c.md").as_deref(), Some("fix2.md"));
}

#[test]
fn a_note_cannot_be_linked_to_itself() {
    let h = indexed(&[
        ("a.md", "---\ncorrects: b.md\n---\ngate one\n"),
        ("b.md", "gate two\n"),
    ]);
    let (said, err) = Mcp::start(&h).text(
        "link",
        json!({ "from": "a.md", "kind": "corrects", "to": "a.md" }),
    );
    assert!(err && said.contains("cannot be linked to itself"), "{said}");
    let rows: i64 = rusqlite::Connection::open(h.store_db())
        .unwrap()
        .query_row("SELECT COUNT(*) FROM supersessions", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 0);
}

fn refused_rows(h: &super::Home) -> Vec<(String, String, String)> {
    let c = rusqlite::Connection::open(h.store_db()).unwrap();
    let mut st = c
        .prepare(
            "SELECT a.path, b.path, s.state FROM supersessions s
             JOIN notes a ON a.id = s.from_note JOIN notes b ON b.id = s.to_note ORDER BY 1, 2",
        )
        .unwrap();
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .map(|r| r.unwrap())
        .collect()
}

#[test]
fn link_with_refuse_writes_a_refused_row() {
    let h = indexed(&[("a.md", "gate one\n"), ("b.md", "gate two\n")]);
    let (said, err) = Mcp::start(&h).text(
        "link",
        json!({ "from": "b.md", "kind": "supersedes", "to": "a.md", "refuse": true }),
    );
    assert!(!err, "{said}");
    assert!(said.starts_with("Refused: <note "), "{said}");
    assert!(said.contains(" does not replace <note "), "{said}");
    assert_eq!(
        refused_rows(&h),
        vec![("b.md".into(), "a.md".into(), "refused".into())]
    );
    let out = h.run(&["link", "a.md", "supersedes", "b.md", "--refuse"]);
    assert!(out.contains("refused: a.md does not replace b.md"), "{out}");
    assert_eq!(
        refused_rows(&h),
        vec![("b.md".into(), "a.md".into(), "refused".into())]
    );
}

#[test]
fn refuse_needs_supersedes() {
    let h = indexed(&[("a.md", "gate one\n"), ("b.md", "gate two\n")]);
    let (said, err) = Mcp::start(&h).text(
        "link",
        json!({ "from": "b.md", "kind": "corrects", "to": "a.md", "refuse": true }),
    );
    assert!(err, "{said}");
    assert!(said.contains("supersedes"), "{said}");
    assert_eq!(refused_rows(&h), vec![]);
}

#[test]
fn a_link_after_a_refusal_accepts_the_pair() {
    let h = indexed(&[("a.md", "gate one\n"), ("b.md", "gate two\n")]);
    h.run(&["link", "b.md", "supersedes", "a.md", "--refuse"]);
    let out = h.run(&["link", "b.md", "supersedes", "a.md"]);
    assert!(out.contains("linked: b.md supersedes a.md"), "{out}");
    assert_eq!(
        refused_rows(&h),
        vec![("b.md".into(), "a.md".into(), "accepted".into())]
    );
}

#[test]
fn refuse_needs_supersedes_at_the_command_line_too() {
    let h = indexed(&[("a.md", "gate one\n"), ("b.md", "gate two\n")]);
    let out = h
        .brain()
        .args(["link", "b.md", "copy-of", "a.md", "--refuse"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("its kind is supersedes"), "{err}");
    assert_eq!(refused_rows(&h), vec![]);
}

/// A line in the person's own file outranks a refusal brain would keep beside it, so brain says
/// so rather than record a no that changes nothing.
#[test]
fn a_refusal_of_what_the_file_itself_says_is_refused() {
    let h = indexed(&[
        ("a.md", "gate one\n"),
        ("b.md", "---\nsupersedes: \"[[a]]\"\n---\ngate two\n"),
    ]);
    for (from, to) in [("b.md", "a.md"), ("a.md", "b.md")] {
        let (said, err) = Mcp::start(&h).text(
            "link",
            json!({ "from": from, "kind": "supersedes", "to": to, "refuse": true }),
        );
        assert!(err, "{said}");
        assert!(said.contains("b.md already overtakes a.md"), "{said}");
        assert_eq!(refused_rows(&h), vec![]);
    }
}

/// A correction marks the pair whatever a supersedes row says, so a refusal of it is turned down
/// too.
#[test]
fn a_refusal_of_a_corrected_pair_is_refused() {
    let h = indexed(&[
        ("a.md", "gate one\n"),
        ("b.md", "---\ncorrects: a.md\n---\ngate two\n"),
    ]);
    let (said, err) = Mcp::start(&h).text(
        "link",
        json!({ "from": "b.md", "kind": "supersedes", "to": "a.md", "refuse": true }),
    );
    assert!(err, "{said}");
    assert!(said.contains("b.md already overtakes a.md"), "{said}");
    assert_eq!(refused_rows(&h), vec![]);
}
