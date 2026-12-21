//! Conflict copies, names that collide, and what a death part way through a pass leaves behind.

use brain_sync::folder::Why;
use brain_sync::{Intent, Origin};
use brain_wire::Id;

use crate::pass::{Pass, deleted, pass, put, sha};
use crate::support::{FILE, FILE_2, LOG};

const COPY: &str = "a (conflict, Desk, 2026-12-19 1234).md";

fn origin(p: &Pass, file: Id) -> Origin {
    p.state.file(LOG, file).unwrap().unwrap().origin
}

/// The intent for `FILE` at version 2, over a file holding `old`.
fn intend_over(p: &Pass, old: Option<&str>, new: &str) {
    let row = Intent {
        file: FILE,
        path: "a.md".into(),
        version: 2,
        body_hash: sha(new),
        replaces_hash: old.map(sha),
        body: Some(new.into()),
        origin: Origin::Received,
    };
    p.state.intend(LOG, &[row]).unwrap();
}

#[test]
fn edits_made_one_after_the_other_never_leave_a_conflict_copy() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "one\n")]);
    let got = p.arrive(vec![put(2, FILE, "a.md", "two\n")]);
    assert!(got.conflicts.is_empty());
    // This computer's own change, recorded by `push`, edited again before it comes back.
    let row = Intent {
        file: FILE,
        path: "a.md".into(),
        version: 3,
        body_hash: sha("mine\n"),
        replaces_hash: Some(sha("mine\n")),
        body: Some("mine\n".into()),
        origin: Origin::Received,
    };
    p.state.intend(LOG, &[row]).unwrap();
    p.state.written(LOG, &[FILE], None).unwrap();
    p.write("a.md", "mine, again\n");
    let got = p.arrive(vec![put(3, FILE, "a.md", "mine\n")]);
    assert!(got.conflicts.is_empty());
    assert_eq!(p.files(), ["a.md"]);
    assert_eq!(p.read("a.md"), "mine, again\n");
}

#[test]
fn two_edits_of_one_version_keep_both() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "base\n")]);
    p.write("a.md", "mine\n");
    let got = p.arrive(vec![put(2, FILE, "a.md", "theirs\n")]);
    assert_eq!(p.read("a.md"), "theirs\n");
    assert_eq!(p.read(COPY), "mine\n");
    assert_eq!(got.conflicts.len(), 1);
    assert_eq!(got.conflicts[0].copy.to_str(), Some(COPY));
    let found = p.changes();
    assert_eq!(found.len(), 1, "the copy goes out as a new file");
    assert_eq!((found[0].path.as_str(), found[0].base), (COPY, None));
    assert_eq!(origin(&p, found[0].file), Origin::Local);
}

#[test]
fn a_conflict_copy_is_never_written_over() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "base\n")]);
    p.write(COPY, "something else\n");
    p.write("a.md", "mine\n");
    let got = p.arrive(vec![put(2, FILE, "a.md", "theirs\n")]);
    assert_eq!(p.read(COPY), "something else\n");
    let second = got.conflicts[0].copy.to_str().unwrap().to_string();
    assert_eq!(second, "a (conflict, Desk, 2026-12-19 1234) (2).md");
    assert_eq!(p.read(&second), "mine\n");
}

#[test]
fn a_computer_name_cannot_steer_the_copys_path() {
    let mut p = pass();
    p.here.computer = "../..\\evil:\u{7}".into();
    p.arrive(vec![put(1, FILE, "a.md", "base\n")]);
    p.write("a.md", "mine\n");
    p.arrive(vec![put(2, FILE, "a.md", "theirs\n")]);
    assert_eq!(
        p.files(),
        ["a (conflict, ....evil, 2026-12-19 1234).md", "a.md"]
    );
}

#[test]
fn a_lost_sync_db_overwrites_nothing() {
    let p = pass();
    p.write("a.md", "differs\n");
    p.write("b.md", "same\n");
    let got = p.arrive(vec![
        put(1, FILE, "a.md", "theirs\n"),
        put(2, FILE_2, "b.md", "same\n"),
    ]);
    assert_eq!(got.conflicts.len(), 1);
    assert_eq!(p.read(COPY), "differs\n");
    let sent = p.changes();
    assert_eq!(sent.len(), 1, "only the copy, and no delete");
    assert_eq!(
        (sent[0].path.as_str(), sent[0].body.is_some()),
        (COPY, true)
    );
}

#[test]
fn a_death_between_the_intent_record_and_the_write_sends_no_delete() {
    let p = pass();
    intend_over(&p, None, "new\n");
    assert!(p.changes().is_empty());
    p.arrive(vec![put(2, FILE, "a.md", "new\n")]);
    assert_eq!(p.read("a.md"), "new\n");
    assert_eq!(origin(&p, FILE), Origin::Received);
}

#[test]
fn a_death_between_the_write_and_marking_it_written_changes_nothing() {
    let p = pass();
    intend_over(&p, None, "new\n");
    p.write("a.md", "new\n");
    let got = p.arrive(vec![put(2, FILE, "a.md", "new\n")]);
    assert!(got.conflicts.is_empty());
    assert_eq!(p.files(), ["a.md"]);
    assert_eq!(origin(&p, FILE), Origin::Received, "still received");
    assert!(p.changes().is_empty());
}

#[test]
fn a_newer_version_over_an_unwritten_row_sends_no_old_text() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "old\n")]);
    intend_over(&p, Some("old\n"), "middle\n");
    assert!(p.changes().is_empty());
    let got = p.arrive(vec![put(3, FILE, "a.md", "newest\n")]);
    assert!(got.conflicts.is_empty());
    assert_eq!(p.read("a.md"), "newest\n");
    assert_eq!(p.files(), ["a.md"]);
    assert!(p.changes().is_empty());
}

#[test]
fn an_empty_file_left_by_a_power_cut_is_written_again() {
    let p = pass();
    intend_over(&p, None, "new\n");
    p.write("a.md", "");
    assert!(p.changes().is_empty(), "and never sent");
    let got = p.arrive(vec![put(2, FILE, "a.md", "new\n")]);
    assert!(got.conflicts.is_empty());
    assert_eq!(p.read("a.md"), "new\n");
}

#[test]
fn a_death_between_the_conflict_copy_and_the_intent_loses_no_edit() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "base\n")]);
    p.write("a.md", "mine\n");
    // The copy was made and nothing else recorded.
    p.write(COPY, "mine\n");
    p.arrive(vec![put(2, FILE, "a.md", "theirs\n")]);
    assert_eq!(p.files(), [COPY, "a.md"], "the copy is used again");
    assert_eq!(p.read(COPY), "mine\n");
    assert_eq!(p.read("a.md"), "theirs\n");
    let sent = p.changes();
    assert_eq!((sent.len(), sent[0].path.as_str()), (1, COPY));
}

#[test]
fn a_death_before_a_delete_of_an_unwritten_row_sends_the_old_text_to_nobody() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "old\n")]);
    intend_over(&p, Some("old\n"), "new\n");
    p.arrive(vec![deleted(3, FILE)]);
    assert!(p.files().is_empty());
    assert!(p.changes().is_empty());
}

/// The row of a crashed write says what the file held before it. A delete that starts and cannot
/// finish does not put the text that was never written in its place, or the old text would pass
/// for an edit made here and go out as a new file.
#[test]
fn an_unwritten_row_does_not_lose_what_its_file_held_to_a_move_that_fails() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "old\n")]);
    intend_over(&p, Some("old\n"), "new\n");
    let archive = p.vault.root.join(&p.vault.layout.archive);
    std::fs::create_dir_all(archive.parent().unwrap()).unwrap();
    std::fs::write(&archive, "in the way").unwrap();
    let got = p.arrive(vec![deleted(3, FILE)]);
    assert_eq!(got.left_out.len(), 1);
    let row = p.state.file(LOG, FILE).unwrap().unwrap();
    assert_eq!(
        (row.replaces_hash, row.written),
        (Some(sha("old\n")), false)
    );

    std::fs::remove_file(&archive).unwrap();
    p.arrive(vec![deleted(3, FILE)]);
    assert!(p.files().is_empty());
    assert!(p.changes().is_empty());
}

#[test]
fn an_unwritten_row_whose_next_version_is_left_out_holds_nothing_back() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "old\n")]);
    intend_over(&p, Some("old\n"), "new\n");
    let private = "---\nvisibility: private\n---\nx\n";
    p.arrive(vec![put(3, FILE, "a.md", private)]);
    assert_eq!(p.state.cursor(LOG).unwrap(), 3);
    assert!(p.changes().is_empty());
}

#[test]
fn a_copy_recorded_but_not_marked_does_not_hold_the_cursor() {
    let p = pass();
    let row = Intent {
        file: FILE_2,
        path: COPY.into(),
        version: 0,
        body_hash: sha("mine\n"),
        replaces_hash: None,
        body: Some("mine\n".into()),
        origin: Origin::Local,
    };
    p.state.intend(LOG, &[row]).unwrap();
    p.write(COPY, "mine\n");
    p.arrive(vec![put(1, FILE, "a.md", "a\n")]);
    assert_eq!(p.state.cursor(LOG).unwrap(), 1);
}

#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_written_stays_unwritten_and_moves_no_cursor() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    let p = pass();
    let locked = p.folder.join("locked");
    fs::create_dir(&locked).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o500)).unwrap();
    if fs::write(locked.join("probe"), "").is_ok() {
        return;
    }
    p.arrive(vec![
        put(1, FILE, "locked/a.md", "a\n"),
        put(2, FILE_2, "b.md", "b\n"),
    ]);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(p.read("b.md"), "b\n");
    assert_eq!(p.state.cursor(LOG).unwrap(), 1);
    assert!(!p.state.file(LOG, FILE).unwrap().unwrap().written);
    assert!(p.changes().is_empty());
}

#[test]
fn names_that_fold_together_both_survive() {
    let p = pass();
    p.arrive(vec![
        put(1, FILE, "Plan.md", "one\n"),
        put(2, FILE_2, "plan.md", "two\n"),
        put(3, Id([30; 16]), "caf\u{e9}.md", "composed\n"),
        put(4, Id([31; 16]), "cafe\u{301}.md", "decomposed\n"),
    ]);
    assert_eq!(p.files().len(), 4, "{:?}", p.files());
    assert_eq!(p.read("Plan.md"), "one\n");
    assert_eq!(p.read("plan (2).md"), "two\n");
    assert_eq!(p.read("caf\u{e9}.md"), "composed\n");
    assert_eq!(p.read("cafe\u{301} (2).md"), "decomposed\n");
    // A later version keeps the number it was given.
    p.arrive(vec![put(5, FILE_2, "plan.md", "two again\n")]);
    assert_eq!(p.read("plan (2).md"), "two again\n");
}

#[test]
fn a_name_this_system_cannot_write_is_named_and_holds_nothing_back() {
    let p = pass();
    let long = format!("{}.md", "a".repeat(300));
    let got = p.arrive(vec![put(1, FILE, &long, "x"), put(2, FILE_2, "b.md", "b")]);
    assert_eq!(got.left_out[0].why, Why::CannotWrite);
    assert_eq!(p.files(), ["b.md"]);
    assert_eq!(p.state.cursor(LOG).unwrap(), 2);
}

#[test]
fn a_canary_entry_writes_no_file() {
    let p = pass();
    let canary = brain_seal::Act::Canary {
        file: FILE.0,
        blob: [0; 32],
    };
    p.arrive(vec![crate::pass::applied(1, canary, Some("x"))]);
    assert!(p.files().is_empty());
    assert_eq!(p.state.cursor(LOG).unwrap(), 1);
}
