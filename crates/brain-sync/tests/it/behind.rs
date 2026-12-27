//! A file whose newer text in the log was left out here: nothing here is put over it.

use std::fs;

use crate::local::synced;
use crate::pass::{Pass, deleted, moved, pass, pulled, put};
use crate::support::{FILE, FILE_2, LOG};
use brain_sync::folder::{FolderError, Judged, Why, apply, local_changes};
use brain_wire::Id;

const PRIVATE: &str = "---\nvisibility: private\n---\ntheirs, newer\n";

/// A rename to a name no disk holds.
fn unholdable(seq: u64) -> brain_sync::Applied {
    moved(seq, FILE, &format!("{}.md", "n".repeat(253)))
}

/// The two ways every system leaves a word out: a text no folder sends, which puts the file
/// behind, and a name no disk holds, which says nothing newer of the text.
fn words() -> [brain_sync::Applied; 2] {
    [put(2, FILE, "a.md", PRIVATE), unholdable(2)]
}

/// `a.md` as sync wrote it, and then `word`, which this computer leaves out.
fn behind(word: brain_sync::Applied) -> Pass {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "old\n")]);
    let got = p.arrive(vec![word]);
    assert_eq!(got.left_out.len(), 1, "{:?}", got.left_out);
    assert_eq!(p.read("a.md"), "old\n");
    p
}

/// The one change found is `text` as a file the log does not have.
fn only_a_new_file(p: &Pass, path: &str, text: &str) {
    let found = p.changes();
    assert_eq!(found.len(), 1, "{found:?}");
    let one = &found[0];
    assert!(one.file != FILE && one.file != FILE_2, "{one:?}");
    assert_eq!(
        (one.base, one.moved, one.path.as_str()),
        (None, false, path)
    );
    assert_eq!(one.body.as_deref(), Some(text.as_bytes()));
}

/// The one change found, which is of `FILE` at `a.md` on version `base`: a put of `text`, or a
/// delete where there is none.
fn only_of_the_file(p: &Pass, base: u64, text: Option<&str>) {
    let found = p.changes();
    assert_eq!(found.len(), 1, "{found:?}");
    let one = &found[0];
    assert_eq!(
        (one.file, one.base, one.moved, one.path.as_str()),
        (FILE, Some(base), false, "a.md")
    );
    assert_eq!(one.body.as_deref(), text.map(str::as_bytes));
}

/// The folder looks like a disk that is not there.
fn away(p: &Pass) {
    let got = local_changes(&p.state, &p.vault, &p.folder, LOG, &p.here, &|_, _| {
        Judged::Clear
    });
    assert!(matches!(got, Err(FolderError::Away)), "{got:?}");
}

/// Whether the row of `FILE` is there, behind the log and with no text kept.
fn kept_behind(p: &Pass) -> bool {
    let row = p.state.file(LOG, FILE).unwrap();
    row.is_some_and(|row| row.behind && row.body.is_none())
}

#[test]
fn an_edit_under_a_version_left_out_goes_out_as_a_new_file() {
    let p = behind(put(2, FILE, "a.md", PRIVATE));
    p.write("a.md", "mine\n");
    // The log still has the name, so the new file takes a number.
    only_a_new_file(&p, "a (2).md", "mine\n");
    assert!(p.state.file(LOG, FILE).unwrap().is_none());
    assert_eq!(p.files(), ["a (2).md"]);
}

/// A name of 253 bytes has no numbered spelling a disk holds.
#[test]
fn an_edit_under_a_version_left_out_waits_until_its_file_can_take_a_number() {
    let p = pass();
    let long = format!("{}.md", "n".repeat(250));
    p.arrive(vec![put(1, FILE, &long, "old\n")]);
    p.arrive(vec![put(2, FILE, &long, PRIVATE)]);
    p.write(&long, "mine\n");
    for _ in 0..2 {
        let found = p.changed();
        assert_eq!(found.changes, []);
        assert_eq!(found.left_out[0].path.to_str(), Some(long.as_str()));
        assert!(p.state.file(LOG, FILE).unwrap().unwrap().behind);
        assert_eq!(p.read(&long), "mine\n");
    }
}

#[test]
fn an_edit_under_a_move_left_out_goes_out_on_the_same_file() {
    let p = behind(unholdable(2));
    p.write("a.md", "mine\n");
    only_of_the_file(&p, 1, Some("mine\n"));
}

#[test]
fn a_delete_under_a_move_left_out_goes_out() {
    let p = behind(unholdable(2));
    fs::remove_file(p.folder.join("a.md")).unwrap();
    only_of_the_file(&p, 1, None);
}

/// The teammate deleted here and renamed there: the push of the delete met the rename, which is
/// pulled with nothing left here to carry it.
#[test]
fn a_delete_beside_a_teammates_rename_still_goes_out() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "old\n")]);
    fs::remove_file(p.folder.join("a.md")).unwrap();
    only_of_the_file(&p, 1, None);
    p.arrive(vec![moved(2, FILE, "b.md")]);
    only_of_the_file(&p, 1, None);
}

#[test]
fn a_move_left_out_and_taken_back_leaves_the_file_as_any_other() {
    for edit in [None, Some("mine\n")] {
        let p = behind(unholdable(2));
        p.arrive(vec![moved(3, FILE, "a.md")]);
        match edit {
            Some(text) => p.write("a.md", text),
            None => fs::remove_file(p.folder.join("a.md")).unwrap(),
        }
        only_of_the_file(&p, 3, edit);
    }
}

#[test]
fn a_delete_under_a_version_left_out_sends_nothing_at_any_pass() {
    let p = behind(put(2, FILE, "a.md", PRIVATE));
    fs::remove_file(p.folder.join("a.md")).unwrap();
    for _ in 0..2 {
        assert_eq!(p.changes(), []);
        assert!(kept_behind(&p));
    }
}

#[test]
fn a_new_file_at_the_name_of_a_deleted_note_behind_goes_out_under_a_number() {
    let p = behind(put(2, FILE, "a.md", PRIVATE));
    fs::remove_file(p.folder.join("a.md")).unwrap();
    assert_eq!(p.changes(), []);
    p.write("a.md", "another\n");
    only_a_new_file(&p, "a (2).md", "another\n");
}

#[test]
fn a_deleted_note_behind_comes_back_with_the_next_text() {
    let p = behind(put(2, FILE, "a.md", PRIVATE));
    fs::remove_file(p.folder.join("a.md")).unwrap();
    assert_eq!(p.changes(), []);
    p.arrive(vec![put(3, FILE, "a.md", "newer\n")]);
    assert_eq!(p.read("a.md"), "newer\n");
    assert!(!p.state.file(LOG, FILE).unwrap().unwrap().behind);
    assert_eq!(p.changes(), []);
}

#[test]
fn a_deleted_note_behind_is_forgotten_when_the_log_deletes_it() {
    let p = behind(put(2, FILE, "a.md", PRIVATE));
    fs::remove_file(p.folder.join("a.md")).unwrap();
    assert_eq!(p.changes(), []);
    p.arrive(vec![deleted(3, FILE)]);
    assert!(p.state.file(LOG, FILE).unwrap().is_none());
    // The name is free with it.
    p.write("a.md", "another\n");
    only_a_new_file(&p, "a.md", "another\n");
}

/// Nothing of a note behind is ever sent as a delete, so its going empties no folder.
#[test]
fn a_folder_that_held_only_notes_behind_takes_a_teammates_new_note() {
    let p = pass();
    p.arrive(vec![
        put(1, FILE, "a.md", "one\n"),
        put(2, FILE_2, "b.md", "two\n"),
    ]);
    p.arrive(vec![
        put(3, FILE, "a.md", PRIVATE),
        put(4, FILE_2, "b.md", PRIVATE),
    ]);
    fs::remove_file(p.folder.join("a.md")).unwrap();
    fs::remove_file(p.folder.join("b.md")).unwrap();
    assert_eq!(p.changes(), []);
    p.arrive(vec![put(5, Id([30; 16]), "c.md", "new\n")]);
    assert_eq!(p.read("c.md"), "new\n");
}

/// One other note is enough: its delete would be sent.
#[test]
fn a_folder_emptied_of_a_note_and_one_behind_is_away() {
    let p = pass();
    p.arrive(vec![
        put(1, FILE, "a.md", "one\n"),
        put(2, FILE_2, "b.md", "two\n"),
    ]);
    p.arrive(vec![put(3, FILE, "a.md", PRIVATE)]);
    fs::remove_file(p.folder.join("a.md")).unwrap();
    fs::remove_file(p.folder.join("b.md")).unwrap();
    away(&p);
}

/// A push moves no cursor, so the next pull brings this computer's own put back, here beside a
/// teammate's rename: the file holds that very text and is not behind.
#[test]
fn ones_own_put_read_back_beside_a_move_left_out_puts_nothing_behind() {
    for edit in [None, Some("mine again\n")] {
        let p = pass();
        p.arrive(vec![put(1, FILE, "a.md", "old\n")]);
        // As a push leaves it.
        synced(&p, FILE, "a.md", "mine\n", 2);
        let got = p.arrive(vec![put(2, FILE, "a.md", "mine\n"), unholdable(3)]);
        assert_eq!(got.left_out.len(), 1, "{:?}", got.left_out);
        assert!(!p.state.file(LOG, FILE).unwrap().unwrap().behind);
        match edit {
            Some(text) => p.write("a.md", text),
            None => fs::remove_file(p.folder.join("a.md")).unwrap(),
        }
        only_of_the_file(&p, 2, edit);
    }
}

/// The relay took the put and its answer was lost, or a death came before the row said so.
#[test]
fn ones_own_put_never_recorded_and_read_back_beside_a_move_left_out_puts_nothing_behind() {
    for recorded in [false, true] {
        let p = pass();
        p.arrive(vec![put(1, FILE, "a.md", "old\n")]);
        if recorded {
            synced(&p, FILE, "a.md", "mine\n", 2);
            p.state.unsettle(LOG, FILE).unwrap();
        } else {
            p.write("a.md", "mine\n");
        }
        p.arrive(vec![put(2, FILE, "a.md", "mine\n"), unholdable(3)]);
        assert_eq!(p.changes(), []);
        assert_eq!(p.files(), ["a.md"]);
        fs::remove_file(p.folder.join("a.md")).unwrap();
        only_of_the_file(&p, 3, None);
    }
}

#[test]
fn a_note_behind_that_holds_the_next_text_already_is_behind_no_more() {
    let p = behind(put(2, FILE, "a.md", PRIVATE));
    p.write("a.md", "newer\n");
    p.arrive(vec![put(3, FILE, "a.md", "newer\n"), unholdable(4)]);
    assert_eq!(p.changes(), []);
    p.write("a.md", "mine\n");
    only_of_the_file(&p, 4, Some("mine\n"));
}

/// The note deleted here keeps its row, and that row is not the renamed file's.
#[test]
fn a_rename_onto_the_name_of_a_deleted_note_behind_is_sent_as_a_move() {
    let p = pass();
    p.arrive(vec![
        put(1, FILE, "a.md", "old\n"),
        put(2, FILE_2, "c.md", "other\n"),
    ]);
    p.arrive(vec![put(3, FILE, "a.md", PRIVATE)]);
    fs::remove_file(p.folder.join("a.md")).unwrap();
    assert_eq!(p.changes(), []);
    fs::rename(p.folder.join("c.md"), p.folder.join("a.md")).unwrap();
    let found = p.changes();
    assert_eq!(found.len(), 1, "{found:?}");
    let one = &found[0];
    assert_eq!((one.file, one.base, one.moved), (FILE_2, Some(2), true));
    // The log still has the other name.
    assert_eq!(one.path, "a (2).md");
    assert_eq!(p.read("a (2).md"), "other\n");
    assert!(kept_behind(&p));
}

#[test]
fn a_deleted_note_behind_put_back_with_its_text_is_that_note() {
    let p = behind(put(2, FILE, "a.md", PRIVATE));
    fs::remove_file(p.folder.join("a.md")).unwrap();
    assert_eq!(p.changes(), []);
    p.write("a.md", "old\n");
    assert_eq!(p.changes(), []);
    assert_eq!(p.files(), ["a.md"]);
}

/// A teammate edits the note while it is being renamed here: their text goes to the renamed file.
#[test]
fn a_text_for_a_note_renamed_onto_the_name_of_one_behind_follows_it() {
    let p = pass();
    p.arrive(vec![
        put(1, FILE, "a.md", "old\n"),
        put(2, FILE_2, "c.md", "other\n"),
    ]);
    p.arrive(vec![put(3, FILE, "a.md", PRIVATE)]);
    fs::remove_file(p.folder.join("a.md")).unwrap();
    assert_eq!(p.changes(), []);
    fs::rename(p.folder.join("c.md"), p.folder.join("a.md")).unwrap();
    p.arrive(vec![put(4, FILE_2, "c.md", "other\ntheirs\n")]);
    let texts: Vec<_> = p.files().iter().map(|at| p.read(at)).collect();
    assert_eq!(texts, ["other\ntheirs\n"], "{:?}", p.files());
}

/// The teammate's newer text of the note behind comes under its old name or a new one. The renamed
/// note steps aside only where its name is taken, and is sent as moved in both.
#[test]
fn a_text_for_a_deleted_note_behind_leaves_the_note_renamed_onto_its_name_a_move() {
    for (theirs, to, renamed) in [
        ("a.md", "a.md", "a (2).md"),
        ("b.md", "a.md", "a.md"),
        ("b.md", "A.md", "A.md"),
    ] {
        let p = pass();
        p.arrive(vec![
            put(1, FILE, "a.md", "old\n"),
            put(2, FILE_2, "c.md", "other\n"),
        ]);
        p.arrive(vec![put(3, FILE, "a.md", PRIVATE)]);
        fs::remove_file(p.folder.join("a.md")).unwrap();
        assert_eq!(p.changes(), []);
        fs::rename(p.folder.join("c.md"), p.folder.join(to)).unwrap();
        let got = p.arrive(vec![put(4, FILE, theirs, "newer\n")]);
        assert!(got.conflicts.is_empty(), "{:?}", got.conflicts);
        assert_eq!(p.files().len(), 2, "{:?}", p.files());
        assert_eq!(p.read(theirs), "newer\n");
        assert_eq!(p.read(renamed), "other\n");
        let found = p.changes();
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!((found[0].file, found[0].moved), (FILE_2, true));
        assert_eq!(found[0].path, renamed);
    }
}

/// The note put back under another name is its own file still, and goes where the log says.
#[test]
fn a_deleted_note_behind_put_back_under_another_name_takes_the_teams_name_and_text() {
    for word in [put(3, FILE, "d.md", "newer\n"), moved(3, FILE, "d.md")] {
        let text = if word.body.is_some() {
            "newer\n"
        } else {
            "old\n"
        };
        let p = behind(put(2, FILE, "a.md", PRIVATE));
        fs::remove_file(p.folder.join("a.md")).unwrap();
        assert_eq!(p.changes(), []);
        p.write("x.md", "old\n");
        p.arrive(vec![word]);
        assert_eq!(p.files(), ["d.md"]);
        assert_eq!(p.read("d.md"), text);
        assert_eq!(p.changes(), []);
    }
}

/// Also where the new name differs from the old by case alone, which many disks read as one name.
#[test]
fn a_delete_of_a_note_behind_leaves_the_note_renamed_onto_its_name_a_move() {
    for to in ["a.md", "A.md"] {
        let p = pass();
        p.arrive(vec![
            put(1, FILE, "a.md", "old\n"),
            put(2, FILE_2, "c.md", "other\n"),
        ]);
        p.arrive(vec![put(3, FILE, "a.md", PRIVATE)]);
        fs::remove_file(p.folder.join("a.md")).unwrap();
        assert_eq!(p.changes(), []);
        fs::rename(p.folder.join("c.md"), p.folder.join(to)).unwrap();
        p.arrive(vec![deleted(4, FILE)]);
        assert_eq!(p.read(to), "other\n");
        let rows = p.state.files(LOG).unwrap();
        assert_eq!(rows.len(), 1, "{rows:?}");
        let found = p.changes();
        assert_eq!(found.len(), 1, "{found:?}");
        let one = &found[0];
        assert_eq!((one.file, one.moved, one.path.as_str()), (FILE_2, true, to));
    }
}

/// A note deleted at an earlier pass is no note of the folder any more.
#[test]
fn a_deleted_note_behind_does_not_make_a_folder_of_one_note_look_away() {
    let p = pass();
    p.arrive(vec![
        put(1, FILE, "a.md", "one\n"),
        put(2, FILE_2, "b.md", "two\n"),
    ]);
    p.arrive(vec![put(3, FILE, "a.md", PRIVATE)]);
    fs::remove_file(p.folder.join("a.md")).unwrap();
    assert_eq!(p.changes(), []);
    fs::remove_file(p.folder.join("b.md")).unwrap();
    let found = p.changes();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!((found[0].file, found[0].base), (FILE_2, Some(2)));
    assert!(found[0].body.is_none() && !found[0].moved);
}

/// Put back, it is a note of the folder again: with the disk away nothing is sent as deleted.
#[test]
fn a_deleted_note_behind_that_was_put_back_counts_as_a_note_again() {
    let p = pass();
    p.arrive(vec![
        put(1, FILE, "a.md", "one\n"),
        put(2, FILE_2, "b.md", "two\n"),
    ]);
    p.arrive(vec![put(3, FILE, "a.md", PRIVATE)]);
    fs::remove_file(p.folder.join("a.md")).unwrap();
    assert_eq!(p.changes(), []);
    p.write("a.md", "one\n");
    assert_eq!(p.changes(), []);
    fs::remove_file(p.folder.join("a.md")).unwrap();
    fs::remove_file(p.folder.join("b.md")).unwrap();
    away(&p);
}

#[test]
fn a_rename_under_a_version_left_out_is_sent_as_a_move() {
    for word in words() {
        let p = behind(word);
        fs::rename(p.folder.join("a.md"), p.folder.join("b.md")).unwrap();
        let found = p.changes();
        assert_eq!(found.len(), 1, "{found:?}");
        let one = &found[0];
        assert_eq!((one.file, one.base, one.moved), (FILE, Some(1), true));
        assert_eq!(one.path, "b.md");
    }
}

#[test]
fn a_note_left_as_it_was_under_a_version_left_out_sends_nothing() {
    for word in words() {
        let p = behind(word);
        assert_eq!(p.changes(), []);
        assert!(p.state.file(LOG, FILE).unwrap().is_some());
    }
}

#[test]
fn an_edit_the_index_has_not_read_keeps_its_row_under_a_version_left_out() {
    let p = behind(put(2, FILE, "a.md", PRIVATE));
    p.write("a.md", "mine\n");
    let found = p.changed_as(|_| Judged::NotYet);
    assert_eq!(found.changes, []);
    assert_eq!(found.left_out[0].why, Why::NotRead);
    assert!(p.state.file(LOG, FILE).unwrap().is_some());
    only_a_new_file(&p, "a (2).md", "mine\n");
}

#[test]
fn a_note_deleted_under_a_version_left_out_keeps_its_name_in_the_log() {
    let p = behind(put(2, FILE, "a.md", PRIVATE));
    fs::remove_file(p.folder.join("a.md")).unwrap();
    p.write("A.md", "another\n");
    only_a_new_file(&p, "A (2).md", "another\n");
}

#[test]
fn a_later_version_taken_is_edited_as_any_other() {
    let p = behind(put(2, FILE, "a.md", PRIVATE));
    p.arrive(vec![put(3, FILE, "a.md", "newer\n")]);
    p.write("a.md", "mine\n");
    let found = p.changes();
    assert_eq!((found[0].file, found[0].base), (FILE, Some(3)));
}

/// The file holds the merge already, so the version is taken with nothing written.
#[test]
fn a_later_version_already_in_the_file_is_taken() {
    let p = behind(put(2, FILE, "a.md", PRIVATE));
    p.write("a.md", "old\nnewer\nmine\n");
    p.arrive(vec![put(3, FILE, "a.md", "old\nnewer\n")]);
    let found = p.changes();
    assert_eq!((found[0].file, found[0].base), (FILE, Some(3)), "{found:?}");
}

/// A move says nothing of the text, so what was left out still is.
#[test]
fn a_move_after_a_version_left_out_does_not_take_it() {
    let p = behind(put(2, FILE, "a.md", PRIVATE));
    p.arrive(vec![moved(3, FILE, "c.md")]);
    assert_eq!(p.read("c.md"), "old\n");
    p.write("c.md", "mine\n");
    only_a_new_file(&p, "c (2).md", "mine\n");
}

/// The two swap their names, so the one that is behind steps aside on the way.
#[test]
fn a_note_that_steps_aside_is_still_behind() {
    let p = pass();
    p.arrive(vec![
        put(1, FILE, "a.md", "one\n"),
        put(2, FILE_2, "b.md", "old\n"),
    ]);
    p.arrive(vec![put(3, FILE_2, "b.md", PRIVATE)]);
    p.arrive(vec![
        moved(4, FILE, "t.md"),
        moved(5, FILE, "b.md"),
        moved(6, FILE_2, "a.md"),
    ]);
    assert_eq!(
        (p.read("a.md"), p.read("b.md")),
        ("old\n".into(), "one\n".into())
    );
    p.write("a.md", "mine\n");
    let found = p.changes();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].base, None, "{found:?}");
    assert!(found[0].file != FILE_2, "{found:?}");
}

/// Reads the log again up to 2, with nothing new in it.
fn again(p: &Pass) {
    let mut nothing = pulled(vec![]);
    nothing.cursor = 2;
    apply(&p.state, &p.vault, &p.folder, LOG, &nothing, &p.here).unwrap();
}

#[test]
fn a_row_a_death_left_unwritten_is_still_behind_once_settled() {
    let p = behind(put(2, FILE, "a.md", PRIVATE));
    p.state.unsettle(LOG, FILE).unwrap();
    again(&p);
    assert!(p.state.file(LOG, FILE).unwrap().unwrap().written);
    p.write("a.md", "mine\n");
    only_a_new_file(&p, "a (2).md", "mine\n");
}

#[cfg(unix)]
#[test]
fn a_row_settled_while_its_file_cannot_be_read_is_still_behind() {
    use std::os::unix::fs::PermissionsExt;
    let p = behind(put(2, FILE, "a.md", PRIVATE));
    p.state.unsettle(LOG, FILE).unwrap();
    let at = p.folder.join("a.md");
    let mode = |m| fs::set_permissions(&at, fs::Permissions::from_mode(m)).unwrap();
    mode(0o000);
    // As root the file reads anyway and there is nothing to see.
    if fs::read(&at).is_ok() {
        return;
    }
    again(&p);
    mode(0o600);
    p.write("a.md", "mine\n");
    only_a_new_file(&p, "a (2).md", "mine\n");
}
