//! While the record holds a filter this brain does not know, the doors that read a file straight
//! from disk give a model nothing and say to update: `show` of a file the index does not answer
//! for, the memory indexes of a session start, and `tutorial`. The person at a terminal reads on.

use std::fs;
use std::path::Path;

use serde_json::json;

use super::Home;
use super::brief::{Claude, desk_in_the_notes, started};
use super::filters::{at_terminal, piped, point_at, printed};
use super::mcp::Mcp;

pub(crate) const NEWER: &str = "a newer brain made the record of your notes, so this one reads \
                                no file straight from disk for an AI model: update brain";
pub(crate) const UNREAD: &str = "brain cannot read the record of your notes, which a newer brain \
                                 may have made, so it reads no file straight from disk for an AI \
                                 model: update brain";
const OTHER: &str = "suppliers/other.md";
const RATES: &str = "suppliers/desk/rates.md";

/// A newer brain's filter on `rel`, as its pass keeps it: in the record and in the index.
fn newer_filter(h: &Home, rel: &str) {
    let data = h.home.path().join("data");
    for file in [brain_index::files::BRAIN, brain_index::files::CACHE] {
        let rows = rusqlite::Connection::open(data.join(file))
            .unwrap()
            .execute(
                "UPDATE notes SET filters = '[\"another\"]' WHERE path = ?1",
                [rel],
            );
        assert_eq!(rows.unwrap(), 1, "{file}: {rel}");
    }
}

/// What the database `file` keeps of the filters of `rel`, a row each.
fn kept(h: &Home, file: &str, rel: &str) -> Vec<String> {
    let at = h.home.path().join("data").join(file);
    let conn = rusqlite::Connection::open(at).unwrap();
    let mut st = conn
        .prepare("SELECT filters FROM notes WHERE path = ?1")
        .unwrap();
    st.query_map([rel], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// Has a pass take `rel` out of search, then puts its file back.
fn leaves_search(h: &Home, rel: &str) {
    let at = h.vault.path().join(rel);
    let words = fs::read(&at).unwrap();
    fs::remove_file(&at).unwrap();
    h.run(&["index"]);
    fs::write(&at, words).unwrap();
    assert_eq!(kept(h, brain_index::files::CACHE, rel), [""; 0]);
    assert_eq!(kept(h, brain_index::files::BRAIN, rel), ["[\"another\"]"]);
}

#[test]
fn show_reads_a_model_no_file_while_the_record_holds_a_newer_filter() {
    let h = Home::new();
    h.init();
    h.put(OTHER, "quokka\n");
    h.put("retainers/open.md", "quokka open\n");
    h.run(&["index"]);
    newer_filter(&h, OTHER);
    leaves_search(&h, OTHER);
    // A file no pass has read, and a name with no file: alike, so the line names no file.
    h.put("retainers/new.md", "quokka new\n");
    for path in [OTHER, "retainers/new.md", "retainers/none.md"] {
        let (ok, out, err) = printed(&piped(&h, &["show", path]));
        assert!(!ok && out.is_empty(), "{path}: {out}");
        assert_eq!(err, format!("brain: {NEWER}\n"), "{path}");
    }
    let (ok, out, err) = printed(&at_terminal(&h, &["show", OTHER]));
    assert!(ok && out == "quokka\n", "{out}{err}");
    // What the index answers goes by its rows, as search does.
    let (ok, out, err) = printed(&piped(&h, &["show", "retainers/open.md"]));
    assert!(ok && out == "quokka open\n", "{out}{err}");
}

/// What `said`, a brief, holds: no memory index, and the one line why.
fn refused(said: &str) {
    assert!(!said.contains("the day rate"), "{said}");
    assert_eq!(said.matches(NEWER).count(), 1, "{said}");
}

#[test]
fn a_session_starts_with_no_memory_index_and_one_line_why() {
    let claude = Claude::new();
    let h = desk_in_the_notes(&claude);
    // A second index, outside the notes: one line for them all.
    let outside = claude.memory("-outside", "- [fees](fees.md): the day rate\n");
    let path = h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    let both = config.replace("indexes = [", &format!("indexes = [{}, ", json!(outside)));
    assert_ne!(both, config);
    fs::write(&path, both).unwrap();
    newer_filter(&h, RATES);
    leaves_search(&h, RATES);
    refused(&started(&h, &claude, Path::new("/nowhere")).unwrap());
    // A tool with no session start hook is given the same with its first call.
    let mut m = Mcp::through(&h, "other", &[], &[]);
    let (first, failed) = m.text("room_list", json!({}));
    assert!(!failed, "{first}");
    refused(&first);
}

#[test]
fn a_folder_with_no_memory_index_brings_no_line() {
    let claude = Claude::new();
    let h = desk_in_the_notes(&claude);
    fs::remove_file(h.vault.path().join("suppliers/desk/MEMORY.md")).unwrap();
    newer_filter(&h, RATES);
    leaves_search(&h, RATES);
    let said = started(&h, &claude, Path::new("/nowhere")).unwrap_or_default();
    assert!(!said.contains(NEWER), "{said}");
}

#[test]
fn a_memory_index_goes_by_the_record_whatever_vault_the_index_holds() {
    let claude = Claude::new();
    let h = desk_in_the_notes(&claude);
    newer_filter(&h, RATES);
    let other = tempfile::tempdir().unwrap();
    fs::write(other.path().join("open.md"), "quokka\n").unwrap();
    let notes = h.vault.path().canonicalize().unwrap();
    point_at(&h, &other.path().canonicalize().unwrap());
    h.run(&["index"]);
    point_at(&h, &notes);
    assert_eq!(kept(&h, brain_index::files::CACHE, "open.md"), ["[]"]);
    assert_eq!(
        kept(&h, brain_index::files::BRAIN, RATES),
        ["[\"another\"]"]
    );
    refused(&started(&h, &claude, Path::new("/nowhere")).unwrap());
    let (ok, out, err) = printed(&piped(&h, &["show", RATES]));
    assert!(!ok && out.is_empty(), "{out}");
    assert_eq!(err, format!("brain: {NEWER}\n"));
}

#[test]
fn the_tutorial_says_why_and_no_more_while_the_record_holds_a_newer_filter() {
    let h = Home::new();
    h.init();
    h.put("0-inbox/open.md", "quokka open\n");
    h.put("0-inbox/other.md", "quokka\n");
    h.run(&["index"]);
    newer_filter(&h, "0-inbox/other.md");
    leaves_search(&h, "0-inbox/other.md");
    let mut m = Mcp::spawn(&h, &[], &[]);
    for step in 1..=4 {
        let (said, failed) = m.text("tutorial", json!({ "step": step }));
        assert!(!failed, "{said}");
        assert_eq!(said, NEWER, "{step}");
    }
    assert!(!h.home.path().join("data/setup.json").exists());
}
