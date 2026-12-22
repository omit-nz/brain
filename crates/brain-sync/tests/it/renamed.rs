//! A note renamed on this computer, and changed by a teammate before this computer says so.

use std::fs;

use brain_sync::{Applied, Intent, Local, Origin};

use crate::pass::{Pass, deleted, moved, pass, put, sha};
use crate::support::{FILE, FILE_2, LOG};

/// `a.md` as sync wrote it, renamed here to `to` and not edited.
fn renamed(to: &str) -> Pass {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "one\n")]);
    rename(&p, "a.md", to);
    p
}

fn rename(p: &Pass, from: &str, to: &str) {
    let to = p.folder.join(to);
    fs::create_dir_all(to.parent().unwrap()).unwrap();
    fs::rename(p.folder.join(from), to).unwrap();
}

/// The one change found is the rename, of the note the team already has.
fn only_the_rename(found: &[Local], to: &str, base: u64) {
    assert_eq!(found.len(), 1, "{found:?}");
    let one = &found[0];
    assert_eq!((one.file, one.base, one.moved), (FILE, Some(base), true));
    assert_eq!((one.path.as_str(), one.body.is_some()), (to, false));
}

#[test]
fn a_teammates_delete_takes_a_note_renamed_here_and_sends_nothing() {
    let p = renamed("s/b.md");
    p.arrive(vec![deleted(2, FILE)]);
    assert!(p.files().is_empty(), "{:?}", p.files());
    assert!(p.changes().is_empty(), "the deleted text does not return");
    assert!(p.state.file(LOG, FILE).unwrap().is_none());
    let archive = p.vault.root.join(&p.vault.layout.archive);
    assert!(archive.is_dir(), "it is archived, as any deleted note is");
}

#[test]
fn a_teammates_edit_lands_on_a_note_renamed_here_and_the_rename_goes_out() {
    let p = renamed("b.md");
    let got = p.arrive(vec![put(2, FILE, "a.md", "two\n")]);
    assert!(got.conflicts.is_empty());
    assert_eq!(p.files(), ["b.md"]);
    assert_eq!(p.read("b.md"), "two\n");
    only_the_rename(&p.changes(), "b.md", 2);
}

#[test]
fn a_teammates_rename_moves_a_note_renamed_here() {
    for body in [None, Some("two\n")] {
        let p = renamed("b.md");
        p.arrive(vec![match body {
            None => moved(2, FILE, "c.md"),
            Some(body) => put(2, FILE, "c.md", body),
        }]);
        assert_eq!(p.files(), ["c.md"]);
        assert_eq!(p.read("c.md"), body.unwrap_or("one\n"));
        assert!(p.changes().is_empty());
    }
}

#[test]
fn a_teammates_rename_to_the_same_name_leaves_one_note() {
    let p = renamed("b.md");
    let got = p.arrive(vec![put(2, FILE, "b.md", "two\n")]);
    assert!(got.conflicts.is_empty());
    assert_eq!(p.files(), ["b.md"]);
    assert_eq!(p.read("b.md"), "two\n");
    assert!(p.changes().is_empty());
}

/// Which of the two is the note cannot be told, so neither is deleted and neither written over.
#[test]
fn two_files_with_the_text_of_a_missing_note_are_both_kept() {
    let p = renamed("b.md");
    p.write("c.md", "one\n");
    p.arrive(vec![deleted(2, FILE)]);
    assert_eq!(p.files(), ["b.md", "c.md"]);

    let p = renamed("b.md");
    p.write("c.md", "one\n");
    p.arrive(vec![put(2, FILE, "a.md", "two\n")]);
    assert_eq!(p.files(), ["a.md", "b.md", "c.md"]);
    assert_eq!(p.read("a.md"), "two\n");
    assert_eq!(
        (p.read("b.md"), p.read("c.md")),
        ("one\n".into(), "one\n".into())
    );
}

/// The one file left may be either note, and a teammate deleted only one of them.
#[test]
fn a_file_that_may_be_either_of_two_missing_notes_is_kept() {
    let p = pass();
    p.arrive(vec![
        put(1, FILE, "a.md", "one\n"),
        put(2, FILE_2, "d.md", "one\n"),
    ]);
    fs::remove_file(p.folder.join("d.md")).unwrap();
    rename(&p, "a.md", "b.md");
    p.arrive(vec![put(3, FILE_2, "d.md", "two\n"), deleted(4, FILE)]);
    assert_eq!(p.files(), ["b.md", "d.md"]);
    assert_eq!(
        (p.read("b.md"), p.read("d.md")),
        ("one\n".into(), "two\n".into())
    );
}

#[test]
fn an_edited_or_a_never_sent_file_is_not_taken_for_a_missing_note() {
    let p = renamed("b.md");
    p.write("b.md", "one, and mine\n");
    p.arrive(vec![deleted(2, FILE)]);
    assert_eq!(p.read("b.md"), "one, and mine\n");

    let p = renamed("saved/b.md");
    p.arrive(vec![deleted(2, FILE)]);
    assert_eq!(p.files(), ["saved/b.md"]);
    assert!(p.changes().is_empty());
}

#[test]
fn another_note_arriving_at_the_new_name_takes_it_and_writes_over_nothing() {
    let p = renamed("b.md");
    let got = p.arrive(vec![
        put(2, FILE_2, "b.md", "theirs\n"),
        put(3, FILE, "a.md", "two\n"),
    ]);
    assert!(got.conflicts.is_empty());
    assert_eq!(p.files(), ["b (2).md", "b.md"]);
    assert_eq!(
        (p.read("b (2).md"), p.read("b.md")),
        ("two\n".into(), "theirs\n".into())
    );
    only_the_rename(&p.changes(), "b (2).md", 3);
}

/// A death after the intent of the edit is recorded, before and after its write.
#[test]
fn a_death_while_an_edit_lands_on_a_renamed_note_sends_no_text_and_is_finished() {
    for on_disk in ["one\n", "two\n"] {
        let p = renamed("b.md");
        let row = Intent {
            file: FILE,
            path: "a.md".into(),
            version: 2,
            body_hash: sha("two\n"),
            replaces_hash: Some(sha("one\n")),
            body: Some("two\n".into()),
            origin: Origin::Received,
        };
        p.state.intend(LOG, &[row]).unwrap();
        p.write("b.md", on_disk);
        assert!(p.changes().is_empty(), "{on_disk:?} is sent to nobody");
        p.arrive(vec![put(2, FILE, "a.md", "two\n")]);
        assert_eq!(p.files(), ["b.md"]);
        assert_eq!(p.read("b.md"), "two\n");
        only_the_rename(&p.changes(), "b.md", 2);
    }
}

/// The same death, and the next version is one this computer leaves out.
#[test]
fn a_renamed_note_left_out_after_a_death_is_not_sent_as_a_new_one() {
    let p = renamed("b.md");
    p.state.unsettle(LOG, FILE).unwrap();
    let private = "---\nvisibility: private\n---\nx\n";
    p.arrive(vec![put(3, FILE, "a.md", private)]);
    assert_eq!(p.read("b.md"), "one\n");
    only_the_rename(&p.changes(), "b.md", 3);
}

/// A teammate's new note whose write a death or a refusal stopped was never on this disk, so the
/// person's own unsent note of the same text is not it.
fn never_written(last: Applied, kept: &[&str]) {
    let p = pass();
    let row = Intent {
        file: FILE,
        path: "t.md".into(),
        version: 2,
        body_hash: sha("# T\n"),
        replaces_hash: None,
        body: Some("# T\n".into()),
        origin: Origin::Received,
    };
    p.state.intend(LOG, &[row]).unwrap();
    p.write("mine.md", "# T\n");
    p.arrive(vec![last]);
    assert_eq!(p.files(), kept);
    only_new(&p.changes(), "mine.md");
}

#[test]
fn the_delete_of_a_note_never_written_here_leaves_the_persons_own_of_the_same_text() {
    never_written(deleted(3, FILE), &["mine.md"]);
}

#[test]
fn a_note_never_written_here_is_written_beside_the_persons_own_of_the_same_text() {
    never_written(put(3, FILE, "t.md", "# T\n"), &["mine.md", "t.md"]);
}

/// The one change found is a new note of the person's.
fn only_new(found: &[Local], path: &str) {
    assert_eq!(found.len(), 1, "{found:?}");
    let one = &found[0];
    assert_eq!(
        (one.path.as_str(), one.base, one.moved),
        (path, None, false)
    );
}

/// Any new note starts empty, so an empty one says nothing of where another went.
fn empty_and_missing() -> Pass {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "")]);
    fs::remove_file(p.folder.join("a.md")).unwrap();
    p.write("Untitled.md", "");
    p
}

#[test]
fn an_empty_note_is_not_sent_as_a_missing_one_renamed() {
    let found = empty_and_missing().changes();
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found.iter().all(|c| !c.moved), "{found:?}");
}

#[test]
fn an_empty_note_is_not_archived_for_a_missing_one() {
    let p = empty_and_missing();
    p.arrive(vec![deleted(2, FILE)]);
    assert_eq!(p.files(), ["Untitled.md"]);
    only_new(&p.changes(), "Untitled.md");
}

#[test]
fn an_edit_of_a_missing_empty_note_does_not_land_in_an_empty_one() {
    let p = empty_and_missing();
    p.arrive(vec![put(2, FILE, "a.md", "two\n")]);
    assert_eq!(p.files(), ["Untitled.md", "a.md"]);
    assert_eq!(p.read("a.md"), "two\n");
    only_new(&p.changes(), "Untitled.md");
}

/// A pull and a send tell a rename by one rule: a note whose name the disk only spells in another
/// Unicode form is not missing, so it does not make the rename of another uncertain.
#[test]
fn a_note_the_disk_spells_another_way_is_not_missing_to_a_pull() {
    let p = pass();
    p.arrive(vec![
        put(1, FILE, "a.md", "one\n"),
        put(2, FILE_2, "caf\u{e9}.md", "one\n"),
    ]);
    rename(&p, "caf\u{e9}.md", "cafe\u{301}.md");
    rename(&p, "a.md", "b.md");
    only_the_rename(&p.changes(), "b.md", 1);
    p.arrive(vec![deleted(3, FILE)]);
    assert_eq!(p.files().len(), 1, "{:?}", p.files());
    assert!(p.changes().is_empty(), "{:?}", p.changes());
}

/// On a disk that ignores case the old name still answers.
#[test]
fn a_change_of_case_here_is_a_rename_to_a_pull_too() {
    let p = renamed("A.md");
    p.arrive(vec![put(2, FILE, "a.md", "two\n")]);
    assert_eq!(p.files(), ["A.md"]);
    assert_eq!(p.read("A.md"), "two\n");
    only_the_rename(&p.changes(), "A.md", 2);
    p.arrive(vec![deleted(3, FILE)]);
    assert!(p.files().is_empty(), "{:?}", p.files());
}
