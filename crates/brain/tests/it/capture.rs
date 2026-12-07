//! Capture, correct and due through the CLI; the MCP server shares the same functions.

use std::collections::HashSet;
use std::fs;

use super::Home;

fn ids_in_inbox(h: &Home) -> Vec<String> {
    h.inbox()
        .iter()
        .map(|n| {
            let text = fs::read_to_string(h.vault.path().join("0-inbox").join(n)).unwrap();
            text.lines()
                .find_map(|l| l.strip_prefix("id: "))
                .unwrap()
                .to_string()
        })
        .collect()
}

#[test]
fn two_captures_with_one_title_both_land() {
    let h = Home::new();
    h.init();
    std::thread::scope(|s| {
        for n in 0..16 {
            let h = &h;
            s.spawn(move || h.run(&["add", &format!("capture {n}"), "--title", "Same"]));
        }
    });
    assert_eq!(h.inbox().len(), 16, "{:?}", h.inbox());
    let ids: HashSet<String> = ids_in_inbox(&h).into_iter().collect();
    assert_eq!(ids.len(), 16);
    let bodies: HashSet<String> = h
        .inbox()
        .iter()
        .map(|n| fs::read_to_string(h.vault.path().join("0-inbox").join(n)).unwrap())
        .map(|t| t.lines().last().unwrap().to_string())
        .collect();
    assert_eq!(bodies.len(), 16, "no capture was written over another");
}

#[test]
fn add_output_is_unchanged() {
    let h = Home::new();
    h.init();
    assert_eq!(
        h.run(&["add", "the gate code", "--title", "Gate"]),
        "0-inbox/gate.md\n"
    );
    assert_eq!(
        h.run(&["add", "another", "--title", "Gate"]),
        "0-inbox/gate-1.md\n"
    );
}

#[test]
fn correct_writes_a_note_that_names_its_target() {
    let h = Home::new();
    h.init();
    let target =
        "---\nid: 0195f2e0-0000-7000-8000-0000000000c1\ntitle: Bins\n---\nbins go out on Monday\n";
    h.put("3-permanent/bins.md", target);
    h.run(&["index"]);
    let rel = h.run(&[
        "--now",
        "2026-11-25T03:00:00Z",
        "correct",
        "0195f2e0-0000-7000-8000-0000000000c1",
        "bins go out on Tuesday since November",
    ]);
    let rel = rel.trim();
    assert!(rel.starts_with("0-inbox/"), "{rel}");
    let note = fs::read_to_string(h.vault.path().join(rel)).unwrap();
    for line in [
        "kind: knowledge",
        "title: Bins\n",
        "corrects: 0195f2e0-0000-7000-8000-0000000000c1",
        "owner: robin",
    ] {
        assert!(note.contains(line), "{line} missing:\n{note}");
    }
    assert!(
        note.ends_with("bins go out on Tuesday since November\n\nCorrects [[bins]].\n"),
        "{note}"
    );
    assert_eq!(
        fs::read_to_string(h.vault.path().join("3-permanent/bins.md")).unwrap(),
        target
    );
    let by_path = h.run(&["correct", "3-permanent/bins.md", "and Thursdays"]);
    assert!(by_path.starts_with("0-inbox/"));
}

#[test]
fn a_correction_keeps_the_title_and_kind_of_what_it_corrects() {
    let h = Home::new();
    h.init();
    h.put(
        "a.md",
        "---\ntitle: Quoting\nkind: rule\n---\nquotes hold 30 days\n",
    );
    h.put(
        "b.md",
        "---\ntitle: Move\nkind: history\n---\nwe moved in May\n",
    );
    // As an earlier brain titled one.
    h.put(
        "c.md",
        "---\ntitle: \"Correction: Bins\"\nkind: rule\n---\nTuesday\n",
    );
    h.run(&["index"]);
    for (target, title, kind) in [
        ("a.md", "title: Quoting\n", "kind: rule\n"),
        ("b.md", "title: Move\n", "kind: history\n"),
        ("c.md", "title: Bins\n", "kind: rule\n"),
    ] {
        let rel = h.run(&["correct", target, "not so"]);
        let note = fs::read_to_string(h.vault.path().join(rel.trim())).unwrap();
        for line in [title, kind] {
            assert!(note.contains(line), "{line} missing:\n{note}");
        }
        assert!(rel.starts_with("0-inbox/correction-"), "{rel}");
    }
}

#[test]
fn correct_names_a_note_by_the_id_its_file_holds_else_its_path() {
    let h = Home::new();
    h.init();
    h.put(
        "held.md",
        "---\nid: 0195f2e0-0000-7000-8000-0000000000c2\n---\nthe id is in the file\n",
    );
    h.put("bare.md", "no id in this file\n");
    h.run(&["index"]);
    for (target, named) in [
        ("held.md", "corrects: 0195f2e0-0000-7000-8000-0000000000c2"),
        ("bare.md", "corrects: bare.md"),
    ] {
        let rel = h.run(&["correct", target, "not so"]);
        let note = fs::read_to_string(h.vault.path().join(rel.trim())).unwrap();
        assert!(note.contains(named), "{named} missing:\n{note}");
    }
}

#[test]
fn correct_refuses_an_unknown_target() {
    let h = Home::new();
    h.init();
    h.put(".obsidian/workspace.md", "editor state\n");
    h.put("_archive/old.md", "archived\n");
    h.put("a.md", "a note\n");
    h.run(&["index"]);
    for target in [
        "0195f2e0-0000-7000-8000-0000000000ff",
        "nothing/here.md",
        ".obsidian/workspace.md",
        "_archive/old.md",
    ] {
        let out = h.brain().args(["correct", target, "x"]).output().unwrap();
        assert_eq!(out.status.code(), Some(1), "{target}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(&format!("no note is {target}")),
            "{target}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    assert!(h.inbox().is_empty());
}

#[test]
fn due_prints_mine_oldest_first() {
    let h = Home::new();
    h.init();
    let note = |owner: &str, review: &str, title: &str| {
        format!("---\ntitle: {title}\nowner: {owner}\nreview: {review}\n---\nbody\n")
    };
    h.put("b.md", &note("robin", "2026-11-30", "Second"));
    h.put("a.md", &note("robin", "2026-11-20", "First"));
    h.put("c.md", &note("dana", "2026-11-20", "Hers"));
    h.put("d.md", &note("robin", "2027-03-01", "Later"));
    h.run(&["index"]);
    let now = ["--now", "2026-11-25T03:00:00Z"];
    let out = h.run(&[now[0], now[1], "due"]);
    assert_eq!(
        out, "2026-11-20  a.md  First\n2026-11-30  b.md  Second\n",
        "within 14 days by default"
    );
    let json = h.json(&[now[0], now[1], "due", "--within", "0", "--json"])["due"].clone();
    assert_eq!(json.as_array().unwrap().len(), 1);
    assert_eq!(json[0]["path"], "a.md");
    let empty = Home::new();
    empty.init();
    assert_eq!(empty.run(&["due"]), "nothing of yours is due\n");
}

#[test]
fn a_quoted_title_is_searched_as_written() {
    let h = Home::new();
    h.init();
    h.run(&["add", "the zebra crossing", "--title", "say \"hi\": now"]);
    h.run(&["index"]);
    let v = h.json(&["search", "--json", "zebra"]);
    assert_eq!(v["hits"][0]["title"], "say \"hi\": now", "{v}");
}

fn store(h: &Home) -> rusqlite::Connection {
    rusqlite::Connection::open(h.store_db()).unwrap()
}

fn sha256(bytes: &[u8]) -> Vec<u8> {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).to_vec()
}

/// `brain` with `args`, and what it said on each stream.
fn said(h: &Home, args: &[&str], env: &[(&str, &str)]) -> (String, String) {
    let out = h
        .brain()
        .args(args)
        .envs(env.iter().copied())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    (
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

#[test]
fn a_capture_is_found_by_words_before_the_reply_with_no_daemon() {
    let h = Home::new();
    h.init();
    h.run(&[
        "add",
        "pelicans fly low over the bay",
        "--title",
        "Pelicans",
    ]);
    let v = h.json(&["search", "--json", "pelicans"]);
    assert_eq!(v["hits"][0]["title"], "Pelicans", "{v}");
    // A shared search over a vault with nothing shared never finds it.
    h.share_all();
    let shared = h.json(&["search", "--json", "--shared-only", "pelicans"]);
    assert_eq!(shared["hits"], serde_json::json!([]), "{shared}");
}

#[test]
fn capture_add_and_correct_record_the_hash_they_wrote() {
    let h = Home::new();
    h.init();
    let rel = h.run(&["add", "bins go out on Monday", "--title", "Bins"]);
    let rel = rel.trim();
    let made = |rel: &str| -> Vec<u8> {
        store(&h)
            .query_row("SELECT made_hash FROM notes WHERE path = ?1", [rel], |r| {
                r.get(0)
            })
            .unwrap()
    };
    let bytes = fs::read(h.vault.path().join(rel)).unwrap();
    assert_eq!(made(rel), sha256(&bytes));
    let id = ids_in_inbox(&h).remove(0);
    let fix = h.run(&["correct", &id, "bins go out on Tuesday"]);
    let fix = fix.trim();
    let bytes = fs::read(h.vault.path().join(fix)).unwrap();
    assert_eq!(made(fix), sha256(&bytes));
}

#[test]
fn a_correction_adds_its_row() {
    let h = Home::new();
    h.init();
    h.run(&["add", "bins go out on Monday", "--title", "Bins"]);
    let id = ids_in_inbox(&h).remove(0);
    let fix = h.run(&["correct", &id, "bins go out on Tuesday"]);
    let kind: String = store(&h)
        .query_row(
            "SELECT s.kind FROM supersessions s JOIN notes f ON f.id = s.from_note
             JOIN notes t ON t.id = s.to_note
             WHERE f.path = ?1 AND t.id = ?2 AND s.state = 'accepted'",
            [fix.trim(), &id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(kind, "corrects");
}

#[test]
fn a_status_given_at_capture_writes_no_line() {
    let h = Home::new();
    h.init();
    let rel = h.run(&["add", "ring the plumber", "--status", "open"]);
    let text = fs::read_to_string(h.vault.path().join(rel.trim())).unwrap();
    assert!(!text.contains("status"), "{text}");
    let status: String = store(&h)
        .query_row(
            "SELECT status FROM notes WHERE path = ?1",
            [rel.trim()],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(status, "open");
}

#[test]
fn a_save_nobody_indexes_says_so() {
    let h = Home::new();
    h.init();
    let data = h.home.path().join("data");
    let _held = brain_platform::fs::Lock::try_acquire(&data.join(brain_index::files::WRITER_LOCK))
        .unwrap()
        .unwrap();
    let (out, err) = said(
        &h,
        &["add", "a note nobody indexes"],
        &[("BRAIN_TEST_SAVE_WAIT_MS", "50")],
    );
    assert_eq!(out, "0-inbox/a-note-nobody-indexes.md\n");
    assert!(
        err.contains("Saved. Search will find it once brain has indexed it."),
        "{err}"
    );
    assert!(
        err.contains("brain start") || err.contains("brain daemon"),
        "{err}"
    );
    let v = h.json(&["search", "--json", "nobody"]);
    assert_eq!(v["hits"], serde_json::json!([]), "{v}");
}

#[test]
fn a_save_that_cannot_record_still_saves() {
    let h = Home::new();
    h.init();
    let db = h.store_db();
    fs::remove_file(&db).unwrap();
    fs::create_dir(&db).unwrap();
    let (out, err) = said(&h, &["add", "kept anyway"], &[]);
    assert_eq!(out, "0-inbox/kept-anyway.md\n");
    assert!(
        err.contains("Saved, but brain could not record it"),
        "{err}"
    );
    assert_eq!(h.inbox().len(), 1);
}

#[test]
fn a_save_over_a_deleted_notes_path_is_a_new_note() {
    let h = Home::new();
    h.init();
    h.run(&["add", "first words", "--title", "Same", "--status", "open"]);
    let old = ids_in_inbox(&h).remove(0);
    fs::remove_file(h.vault.path().join("0-inbox/same.md")).unwrap();
    h.run(&["add", "second words", "--title", "Same"]);
    let new = ids_in_inbox(&h).remove(0);
    assert_ne!(old, new);
    let (missed, status): (i64, Option<String>) = store(&h)
        .query_row(
            "SELECT n.missed, n.status FROM notes n WHERE n.id = ?1",
            [&new],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((missed, status), (0, None));
    let set_aside: bool = store(&h)
        .query_row(
            "SELECT here = 0 OR missed = 1 FROM notes WHERE id = ?1",
            [&old],
            |r| r.get(0),
        )
        .unwrap();
    assert!(set_aside, "the old record still holds the path");
}
