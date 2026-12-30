//! While the record holds a filter this brain does not know, the doors that read a file straight
//! from disk give a model nothing and say to update: `show` of a file the index does not answer
//! for, the memory indexes of a session start, and `tutorial`. The person at a terminal reads on.

use std::fs;
use std::path::Path;

use serde_json::json;

use super::Home;
use super::brief::{Claude, desk_in_the_notes, started};
use super::filters::{LATE, OPEN, at_terminal, piped, point_at, printed};
use super::mcp::Mcp;

pub(crate) const NEWER: &str = "a newer brain made the record of your notes, so this one reads \
                                no file straight from disk for an AI model: update brain";
pub(crate) const UNREAD: &str = "brain cannot read the record of your notes, which a newer brain \
                                 may have made, so it reads no file straight from disk for an AI \
                                 model: update brain";
const OTHER: &str = "suppliers/other.md";
const RATES: &str = "suppliers/desk/rates.md";

/// Has the row of `rel` in the database `db` name a filter no brain knows.
fn name_another_filter(db: &Path, rel: &str) {
    let rows = rusqlite::Connection::open(db).unwrap().execute(
        "UPDATE notes SET filters = '[\"another\"]' WHERE path = ?1",
        [rel],
    );
    assert_eq!(rows.unwrap(), 1, "{rel}");
}

/// A newer brain's filter on `rel`, as its pass keeps it: in the record and in the index.
fn newer_filter(h: &Home, rel: &str) {
    let data = h.home.path().join("data");
    for file in [brain_index::files::BRAIN, brain_index::files::CACHE] {
        name_another_filter(&data.join(file), rel);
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
    let brings_none = || {
        let said = started(&h, &claude, Path::new("/nowhere")).unwrap_or_default();
        assert!(!said.contains(NEWER), "{said}");
    };
    brings_none();
    // Nor where the folder named for one is a file.
    let desk = h.vault.path().join("suppliers/desk");
    fs::remove_dir_all(&desk).unwrap();
    fs::write(&desk, "").unwrap();
    brings_none();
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

/// A piped caller is read no file while the record holds a list brain cannot judge, however the
/// path is written. The person at a terminal reads it.
#[test]
fn show_reads_a_piped_caller_no_file_while_a_list_in_the_record_is_beyond_judging() {
    let h = Home::new();
    h.init();
    let lists = [
        ("garbled", "nonsense", UNREAD),
        ("mixed", "[\"another\",\"no-ai\"]", NEWER),
        ("other", "[\"another\"]", NEWER),
    ];
    for (name, ..) in lists {
        h.put(&format!("suppliers/{name}.md"), "quokka\n");
    }
    h.put(OPEN, "quokka open\n");
    h.put(LATE, "quokka late #no-ai\n");
    h.run(&["index"]);
    // A list brain can judge leaves the words to speak, and they hold no tag now.
    h.put(LATE, "quokka late\n");
    let record = h.home.path().join("data").join(brain_index::files::BRAIN);
    let set = |name: &str, filters: &str| {
        for db in [&h.index_db(), &record] {
            let rows = rusqlite::Connection::open(db).unwrap().execute(
                "UPDATE notes SET filters = ?1 WHERE path = ?2",
                rusqlite::params![filters, format!("suppliers/{name}.md")],
            );
            assert_eq!(rows.unwrap(), 1, "{name}");
        }
    };
    for (name, filters, why) in lists {
        set(name, filters);
        for path in [
            format!("suppliers/{name}.md"),
            format!("suppliers//{name}.md"),
            format!("suppliers/./{name}.md"),
        ] {
            let (ok, out, err) = printed(&piped(&h, &["show", &path]));
            assert!(!ok && out.is_empty(), "{path}: {out}");
            assert_eq!(err, format!("brain: {why}\n"), "{path}");
            let (ok, out, err) = printed(&at_terminal(&h, &["show", &path]));
            assert!(ok && out == "quokka\n", "{path}: {out}{err}");
        }
        set(name, "[]");
    }
    for (path, words) in [(OPEN, "quokka open\n"), (LATE, "quokka late\n")] {
        let (ok, out, err) = printed(&piped(&h, &["show", path]));
        assert!(ok && out == words, "{path}: {out}{err}");
    }
    // With no index to ask, and nothing in the record, the file's words are all there is.
    fs::remove_file(h.index_db()).unwrap();
    let (ok, out, err) = printed(&piped(&h, &["show", OPEN]));
    assert!(ok && out == "quokka open\n", "{out}{err}");
}

/// With no index to ask, `show` asks the record for a piped caller.
#[test]
fn show_to_a_piped_caller_with_no_index_goes_by_the_record() {
    let h = Home::new();
    h.init();
    h.put(OTHER, "quokka\n");
    h.put(OPEN, "quokka open\n");
    h.run(&["index"]);
    let record = h.home.path().join("data").join(brain_index::files::BRAIN);
    name_another_filter(&record, OTHER);
    let shown = |path: &str| printed(&piped(&h, &["show", path])).1;
    let asked = |when: &str| {
        for path in [OTHER, OPEN] {
            let (ok, out, err) = printed(&piped(&h, &["show", path]));
            assert!(!ok && out.is_empty(), "{when}: {out}");
            assert_eq!(err, format!("brain: {NEWER}\n"), "{when}: {path}");
        }
        let (ok, out, err) = printed(&at_terminal(&h, &["show", OTHER]));
        assert!(ok && out == "quokka\n", "{when}: {out}{err}");
    };
    made_newer(&h.index_db(), "index");
    asked("a newer index");
    fs::remove_file(h.index_db()).unwrap();
    asked("no index");
    made_newer(&record, "store");
    asked("a newer record");
    // A record from before it held a list holds none.
    rusqlite::Connection::open(&record)
        .unwrap()
        .execute_batch("ALTER TABLE notes DROP COLUMN filters")
        .unwrap();
    asked("a newer record with no list");
    rusqlite::Connection::open(&record)
        .unwrap()
        .execute("DELETE FROM schema_migrations WHERE id = '9999_newer'", [])
        .unwrap();
    assert_eq!(shown(OTHER), "quokka\n");
    // One that is there and cannot be read says no.
    for side in ["-wal", "-shm"] {
        let mut beside = record.clone().into_os_string();
        beside.push(side);
        let _ = fs::remove_file(beside);
    }
    fs::write(&record, "not a database\n".repeat(100)).unwrap();
    let (ok, out, err) = printed(&piped(&h, &["show", OPEN]));
    assert!(!ok && out.is_empty(), "{out}");
    assert_eq!(err, format!("brain: {UNREAD}\n"));
    // With none at all, the file's words are all there is.
    fs::remove_file(&record).unwrap();
    assert_eq!(shown(OPEN), "quokka open\n");
}

#[test]
fn show_to_a_piped_caller_answers_alike_after_a_change_of_case() {
    let h = Home::new();
    h.init();
    h.put(OTHER, "quokka\n");
    h.run(&["index"]);
    let record = h.home.path().join("data").join(brain_index::files::BRAIN);
    for db in [&h.index_db(), &record] {
        name_another_filter(db, OTHER);
    }
    let renamed = "suppliers/Other.md";
    fs::rename(h.vault.path().join(OTHER), h.vault.path().join(renamed)).unwrap();
    let asked = |when: &str| {
        let (ok, out, err) = printed(&piped(&h, &["show", renamed]));
        assert!(!ok && out.is_empty(), "{when}: {out}");
        assert_eq!(err, format!("brain: {NEWER}\n"), "{when}");
    };
    asked("with the index");
    // The person's index still has the old spelling, which only a case-blind disk opens.
    let err = printed(&at_terminal(&h, &["show", renamed])).2;
    assert!(!err.contains(NEWER), "{err}");
    fs::remove_file(h.index_db()).unwrap();
    asked("with the record alone");
    let (ok, out, err) = printed(&at_terminal(&h, &["show", renamed]));
    assert!(ok && out == "quokka\n", "{out}{err}");
}

/// A newer brain may keep its filters elsewhere, so a step of the store this one does not know
/// is enough, whatever the lists it left say.
#[test]
fn a_newer_record_with_no_other_filter_reads_a_model_no_file() {
    let claude = Claude::new();
    let h = desk_in_the_notes(&claude);
    let record = h.home.path().join("data").join(brain_index::files::BRAIN);
    made_newer(&record, "store");
    fs::remove_file(h.home.path().join("data").join(brain_index::files::CACHE)).unwrap();
    let asked = |when: &str| {
        let (ok, out, err) = printed(&piped(&h, &["show", RATES]));
        assert!(!ok && out.is_empty(), "{when}: {out}");
        assert_eq!(err, format!("brain: {NEWER}\n"), "{when}");
        let said = started(&h, &claude, Path::new("/nowhere")).unwrap_or_default();
        assert!(!said.contains("the day rate"), "{when}: {said}");
    };
    asked("with its lists");
    rusqlite::Connection::open(&record)
        .unwrap()
        .execute_batch("ALTER TABLE notes RENAME TO elsewhere")
        .unwrap();
    asked("with no notes table");
}

/// Marks the database `db` as one a newer brain has written.
fn made_newer(db: &Path, namespace: &str) {
    let rows = rusqlite::Connection::open(db).unwrap().execute(
        "INSERT INTO schema_migrations(namespace, id, applied_at)
         VALUES (?1, '9999_newer', '2026-12-27T00:00:00Z')",
        [namespace],
    );
    assert_eq!(rows.unwrap(), 1);
}

/// This brain's own pass reads a note a newer one held again, and must not unhold it.
#[test]
fn a_pass_keeps_the_filter_names_it_does_not_know() {
    const OPEN: &str = "retainers/open.md";
    const UNREAD: &str = "brain cannot read the record of your notes";
    for (list, kept_as, why) in [
        ("[\"another\",\"no-ai\"]", "[\"another\"]", NEWER),
        ("nonsense", "nonsense", UNREAD),
    ] {
        let h = Home::new();
        h.init();
        h.put(OTHER, "quokka\n");
        h.put(OPEN, "quokka open\n");
        h.run(&["index"]);
        let data = h.home.path().join("data");
        for file in [brain_index::files::BRAIN, brain_index::files::CACHE] {
            let rows = rusqlite::Connection::open(data.join(file))
                .unwrap()
                .execute(
                    "UPDATE notes SET filters = ?1 WHERE path = ?2",
                    [list, OTHER],
                );
            assert_eq!(rows.unwrap(), 1, "{file}");
        }
        // Rules of another release: every note is read again.
        rusqlite::Connection::open(h.index_db())
            .unwrap()
            .execute("UPDATE meta SET value = '0' WHERE key = 'rules'", [])
            .unwrap();
        // Then an index built anew, which has only the record to take the list from.
        for index in ["kept", "built anew"] {
            if index == "built anew" {
                fs::remove_file(h.index_db()).unwrap();
            }
            h.run(&["index"]);
            for file in [brain_index::files::BRAIN, brain_index::files::CACHE] {
                assert_eq!(kept(&h, file, OTHER), [kept_as], "{index}: {file}");
            }
            let (_, out, err) = printed(&piped(&h, &["search", "quokka", "--json"]));
            assert!(
                !out.contains(OTHER) && out.contains(OPEN),
                "{index}: {out}{err}"
            );
            let (ok, out, err) = printed(&piped(&h, &["show", OTHER]));
            assert!(!ok && out.is_empty(), "{index}: {out}");
            assert!(err.contains(why), "{index}: {err}");
        }
    }
}
