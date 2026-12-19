//! One bad file, a rename that changes only the case, freed names and passes that died.

use std::fs;

use brain_sync::folder::{Why, apply};
use brain_sync::{Intent, Origin};
use brain_wire::Id;

use crate::pass::{Pass, deleted, moved, pass, pulled, put, sha};
use crate::support::{FILE, FILE_2, LOG, OTHER};

fn rows(p: &Pass) -> Vec<(String, u64)> {
    let mut rows: Vec<_> = p
        .state
        .files(LOG)
        .unwrap()
        .into_iter()
        .map(|r| (r.path, r.version))
        .collect();
    rows.sort();
    rows
}

#[test]
fn a_name_freed_in_a_pull_is_free_in_the_same_pull() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "one\n")]);
    p.arrive(vec![deleted(2, FILE), put(3, FILE_2, "a.md", "two\n")]);
    assert_eq!(p.files(), ["a.md"]);
    p.arrive(vec![
        moved(4, FILE_2, "b.md"),
        put(5, FILE, "a.md", "three\n"),
    ]);
    assert_eq!(p.files(), ["a.md", "b.md"]);
}

#[test]
fn a_case_only_rename_keeps_one_file_and_archives_nothing() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "Plan.md", "one\n")]);
    let got = p.arrive(vec![moved(2, FILE, "plan.md")]);
    assert!(got.conflicts.is_empty());
    assert_eq!(p.files(), ["plan.md"]);
    assert!(!p.vault.root.join("_archive").exists());
}

#[test]
fn a_case_only_rename_over_an_edit_keeps_the_edit_once() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "Plan.md", "one\n")]);
    p.write("Plan.md", "mine\n");
    let got = p.arrive(vec![put(2, FILE, "plan.md", "theirs\n")]);
    assert_eq!(got.conflicts.len(), 1);
    assert_eq!(p.read("plan.md"), "theirs\n");
    assert_eq!(p.files().len(), 2);
    assert_eq!(p.changes().len(), 1);
}

#[test]
fn a_numbered_file_takes_the_plain_name_once_it_is_free() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a (3).md", "a\n")]);
    p.arrive(vec![moved(2, FILE, "a.md")]);
    assert_eq!(p.files(), ["a.md"]);
}

#[test]
fn a_name_a_local_file_holds_in_another_case_is_numbered() {
    let p = pass();
    p.write("Plan.md", "mine\n");
    p.arrive(vec![put(1, FILE, "plan.md", "theirs\n")]);
    assert_eq!(p.read("Plan.md"), "mine\n");
    assert_eq!(p.read("plan (2).md"), "theirs\n");
}

#[test]
fn a_copy_made_again_after_a_death_keeps_one_row() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "base\n")]);
    p.write("a.md", "mine\n");
    p.arrive(vec![put(2, FILE, "a.md", "theirs\n")]);
    // The same text is in the way of the next version too.
    p.write("a.md", "mine\n");
    let row = p.state.file(LOG, FILE).unwrap().unwrap();
    assert_eq!(row.version, 2);
    p.arrive(vec![put(3, FILE, "a.md", "newer\n")]);
    let copies = rows(&p).into_iter().filter(|(_, v)| *v == 0).count();
    assert_eq!(copies, 1);
}

#[test]
fn a_copy_deleted_before_it_was_sent_is_forgotten() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "base\n")]);
    p.write("a.md", "mine\n");
    let got = p.arrive(vec![put(2, FILE, "a.md", "theirs\n")]);
    fs::remove_file(p.folder.join(&got.conflicts[0].copy)).unwrap();
    p.arrive(vec![]);
    assert_eq!(rows(&p), [("a.md".to_string(), 2)]);
}

#[test]
fn one_file_that_cannot_be_written_stops_no_other() {
    let p = pass();
    p.write("x", "a plain file");
    fs::create_dir(p.folder.join("dir.md")).unwrap();
    let got = p.arrive(vec![
        put(1, FILE, "x/a.md", "a\n"),
        put(2, Id([20; 16]), "dir.md", "d\n"),
        put(3, FILE_2, "b.md", "b\n"),
    ]);
    assert_eq!(p.read("b.md"), "b\n");
    assert!(got.left_out.iter().all(|l| l.why == Why::CannotWrite));
    assert_eq!(got.left_out.len(), 2);
    assert_eq!(p.state.cursor(LOG).unwrap(), 3);
}

#[test]
fn a_long_name_still_gets_its_conflict_copy() {
    let p = pass();
    let name = format!("{}.md", "n".repeat(230));
    p.arrive(vec![put(1, FILE, &name, "base\n")]);
    p.write(&name, "mine\n");
    let got = p.arrive(vec![put(2, FILE, &name, "theirs\n")]);
    assert_eq!(got.conflicts.len(), 1);
    assert_eq!(p.read(&name), "theirs\n");
}

#[test]
fn an_edit_under_a_left_out_version_still_goes_out() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "old\n")]);
    let row = Intent {
        file: FILE,
        path: "a.md".into(),
        version: 2,
        body_hash: sha("new\n"),
        replaces_hash: Some(sha("old\n")),
        body: Some("new\n".into()),
        origin: Origin::Received,
    };
    p.state.intend(LOG, &[row]).unwrap();
    p.write("a.md", "mine\n");
    let private = "---\nvisibility: private\n---\nx\n";
    p.arrive(vec![put(3, FILE, "a.md", private)]);
    let found = p.changes();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].body.as_deref(), Some(b"mine\n".as_slice()));
}

#[test]
fn a_move_of_a_file_never_held_is_named() {
    let p = pass();
    let got = p.arrive(vec![moved(2, FILE, "a.md")]);
    assert_eq!(got.left_out[0].why, Why::Unreadable);
}

#[test]
fn a_log_is_written_only_into_its_own_folder() {
    let p = pass();
    let got = apply(
        &p.state,
        &p.vault,
        &p.folder,
        OTHER,
        &pulled(vec![]),
        &p.here,
    );
    assert!(got.is_err());
}

fn origin(p: &Pass, file: Id) -> Origin {
    p.state.file(LOG, file).unwrap().unwrap().origin
}

#[test]
fn a_conflict_copy_is_local() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "base\n")]);
    p.write("a.md", "mine\n");
    p.arrive(vec![put(2, FILE, "a.md", "theirs\n")]);
    let copy = p.changes().remove(0);
    assert_eq!(origin(&p, copy.file), Origin::Local);
    assert_eq!(origin(&p, FILE), Origin::Received);
}

#[test]
fn an_edited_note_sync_writes_over_is_received_again() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "one\n")]);
    // As `push` leaves it once it has sent this computer's edit.
    p.write("a.md", "mine\n");
    let row = Intent {
        file: FILE,
        path: "a.md".into(),
        version: 2,
        body_hash: sha("mine\n"),
        replaces_hash: Some(sha("mine\n")),
        body: Some("mine\n".into()),
        origin: Origin::Edited,
    };
    p.state.intend(LOG, &[row]).unwrap();
    p.state.written(LOG, &[FILE], None).unwrap();
    // The same text again writes nothing, and it stays edited.
    p.arrive(vec![put(3, FILE, "a.md", "mine\n")]);
    assert_eq!(origin(&p, FILE), Origin::Edited);
    p.arrive(vec![put(4, FILE, "a.md", "theirs\n")]);
    assert_eq!(origin(&p, FILE), Origin::Received);
}

#[test]
fn a_newly_shared_folder_sends_all_its_notes() {
    let p = pass();
    p.state.forget_log(LOG).unwrap();
    p.write("a.md", "a\n");
    p.write("s/b.md", "b\n");
    // The first pull of a new folder holds its control entries alone.
    let head = brain_wire::Head {
        seq: 1,
        hash: [1; 32],
    };
    p.state.raise_high_water(LOG, head).unwrap();
    let mut first = pulled(vec![]);
    first.cursor = 1;
    apply(&p.state, &p.vault, &p.folder, LOG, &first, &p.here).unwrap();
    assert_eq!(p.changes().len(), 2);
}

/// The row a pass records for version 2 of `a.md` before it writes it.
fn second_version_intended(p: &Pass) {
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
}

#[test]
fn removing_or_archiving_a_note_clears_its_merge_base_from_sync_db() {
    let p = pass();
    p.arrive(vec![
        put(1, FILE, "a.md", "one\n"),
        put(2, FILE_2, "b.md", "two\n"),
    ]);
    fs::remove_file(p.folder.join("a.md")).unwrap();
    p.changes();
    assert_eq!(p.state.file(LOG, FILE).unwrap().unwrap().body, None);
    p.arrive(vec![deleted(3, FILE_2)]);
    assert!(p.state.file(LOG, FILE_2).unwrap().is_none());
}

#[test]
fn a_rejoined_computer_never_wipes_what_it_already_had() {
    let p = pass();
    p.write("a.md", "one\n");
    p.arrive(vec![put(1, FILE, "a.md", "one\n")]);
    let row = p.state.file(LOG, FILE).unwrap().unwrap();
    assert_eq!(row.origin, Origin::Local);
}

#[test]
fn a_death_before_an_updates_write_sends_the_old_text_to_nobody() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "one\n")]);
    second_version_intended(&p);
    assert!(p.changes().is_empty());
}

#[test]
fn a_death_after_a_batch_and_before_the_mark_makes_no_conflict_copy() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "one\n")]);
    second_version_intended(&p);
    p.write("a.md", "two\n");
    let got = p.arrive(vec![put(2, FILE, "a.md", "two\n")]);
    assert!(got.conflicts.is_empty());
    assert_eq!(p.files(), ["a.md"]);
    assert!(p.state.file(LOG, FILE).unwrap().unwrap().written);
}

/// A pass that renamed `a.md` to `to` and died before recording where.
fn died_moving(p: &Pass, to: &str) {
    p.arrive(vec![put(1, FILE, "a.md", "one\n")]);
    let row = p.state.file(LOG, FILE).unwrap().unwrap();
    let unsettled = Intent {
        file: FILE,
        path: row.path,
        version: row.version,
        body_hash: row.body_hash,
        replaces_hash: Some(row.body_hash),
        body: row.body,
        origin: row.origin,
    };
    p.state.intend(LOG, &[unsettled]).unwrap();
    fs::rename(p.folder.join("a.md"), p.folder.join(to)).unwrap();
}

#[test]
fn a_death_after_a_move_sends_no_new_file() {
    let p = pass();
    died_moving(&p, "b.md");
    assert!(p.changes().is_empty());
    p.arrive(vec![moved(2, FILE, "b.md")]);
    assert_eq!(p.files(), ["b.md"]);
    assert!(p.changes().is_empty());
}

#[test]
fn a_death_between_the_two_steps_of_a_case_rename_strands_nothing() {
    let p = pass();
    let by = format!(".brain-rename-{}", FILE.hex());
    died_moving(&p, &by);
    p.write(&by, "mine\n");
    let got = p.arrive(vec![put(2, FILE, "A.md", "two\n")]);
    assert_eq!(got.conflicts.len(), 1);
    assert_eq!(p.read("A.md"), "two\n");
    let copy = got.conflicts[0].copy.to_str().unwrap();
    assert_eq!(p.read(copy), "mine\n");
    assert!(!p.files().contains(&by));
}

#[cfg(unix)]
#[test]
fn a_first_pass_that_one_file_holds_still_sends_the_others() {
    use std::os::unix::fs::PermissionsExt;
    let p = crate::pass::fresh();
    let locked = p.folder.join("locked");
    fs::create_dir(&locked).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o500)).unwrap();
    // As root the folder takes the write and there is nothing to see.
    if fs::write(locked.join("probe"), "").is_ok() {
        return;
    }
    p.arrive(vec![
        put(1, FILE, "locked/a.md", "one\n"),
        put(2, FILE_2, "b.md", "two\n"),
    ]);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(p.state.cursor(LOG).unwrap(), 0);
    p.write("b.md", "mine\n");
    assert_eq!(p.changes()[0].path, "b.md");
}

#[test]
fn a_move_of_a_note_restored_here_takes_its_text_from_the_disk() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "one\n")]);
    fs::remove_file(p.folder.join("a.md")).unwrap();
    p.changes();
    p.write("a.md", "one\n");
    p.arrive(vec![moved(2, FILE, "b.md")]);
    assert_eq!(p.files(), ["b.md"]);
}

#[test]
fn a_folder_of_one_note_emptied_sends_its_delete() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "one\n")]);
    fs::remove_file(p.folder.join("a.md")).unwrap();
    assert_eq!(p.changes().len(), 1);
}

#[test]
fn a_name_the_disk_hands_back_decomposed_is_no_move() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "caf\u{e9}.md", "one\n")]);
    fs::remove_file(p.folder.join("caf\u{e9}.md")).unwrap();
    p.write("cafe\u{301}.md", "one\n");
    assert!(p.changes().is_empty());
}

#[test]
fn a_conflict_copy_of_an_adopted_file_leaves_it_local() {
    let p = pass();
    p.write("a.md", "one\n");
    p.arrive(vec![put(1, FILE, "a.md", "one\n")]);
    p.write("a.md", "mine\n");
    let got = p.arrive(vec![put(2, FILE, "a.md", "theirs\n")]);
    assert_eq!(got.conflicts.len(), 1);
    let rows = p.state.files(LOG).unwrap();
    assert!(rows.iter().all(|r| r.origin == Origin::Local));
}

#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_read_is_named_and_holds_the_cursor() {
    use std::os::unix::fs::PermissionsExt;
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "one\n")]);
    let at = p.folder.join("a.md");
    fs::set_permissions(&at, fs::Permissions::from_mode(0o000)).unwrap();
    // As root the file reads anyway and there is nothing to see.
    if fs::read(&at).is_ok() {
        return;
    }
    let got = p.arrive(vec![deleted(2, FILE)]);
    assert_eq!(got.left_out[0].path.to_str(), Some("a.md"));
    assert_eq!(got.left_out[0].why, Why::Unreadable);
    assert_eq!(p.state.cursor(LOG).unwrap(), 1);
}

#[test]
fn a_file_stranded_by_a_dead_rename_shows_beside_a_new_one_of_its_old_name() {
    let p = pass();
    let by = format!(".brain-rename-{}", FILE.hex());
    died_moving(&p, &by);
    p.write("a.md", "new\n");
    p.arrive(vec![]);
    assert_eq!(p.files(), ["a (2).md", "a.md"]);
    assert_eq!(p.read("a (2).md"), "one\n");
    assert_eq!(p.read("a.md"), "new\n");
    let sent = p.changes();
    assert_eq!((sent.len(), sent[0].path.as_str()), (1, "a.md"));
    assert_eq!(sent[0].base, None, "and the old text is not sent again");

    let got = p.arrive(vec![put(2, FILE, "a.md", "two\n")]);
    assert_eq!(p.read("a.md"), "two\n");
    let copy = got.conflicts[0].copy.to_str().unwrap();
    assert_eq!(p.read(copy), "new\n");
    assert_eq!(p.files(), [copy, "a.md"]);
}

#[cfg(unix)]
#[test]
fn a_rename_that_cannot_be_finished_is_named_and_stops_no_other() {
    use std::os::unix::fs::PermissionsExt;
    let p = pass();
    p.arrive(vec![put(1, FILE, "s/a.md", "one\n")]);
    let folder = p.folder.join("s");
    let by = folder.join(format!(".brain-rename-{}", FILE.hex()));
    let row = p.state.file(LOG, FILE).unwrap().unwrap();
    let unsettled = Intent {
        file: FILE,
        path: row.path,
        version: row.version,
        body_hash: row.body_hash,
        replaces_hash: Some(row.body_hash),
        body: row.body,
        origin: row.origin,
    };
    p.state.intend(LOG, &[unsettled]).unwrap();
    fs::rename(folder.join("a.md"), by).unwrap();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o500)).unwrap();
    // As root the folder takes the write and there is nothing to see.
    if fs::write(folder.join("probe"), "").is_ok() {
        return;
    }
    let got = p.arrive(vec![put(2, FILE_2, "b.md", "two\n")]);
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(got.left_out[0].path.to_str(), Some("s/a.md"));
    assert_eq!(p.read("b.md"), "two\n");
}

// macOS keeps one of the two forms, so it cannot hold this pair.
#[cfg(not(target_os = "macos"))]
#[test]
fn a_second_unicode_form_beside_a_note_is_not_sent_as_its_edit() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "caf\u{e9}.md", "one\n")]);
    p.write("cafe\u{301}.md", "other\n");
    let sent = p.changes();
    assert_eq!((sent.len(), sent[0].base), (1, None));
    assert_ne!(sent[0].file, FILE);
}

#[test]
fn an_edited_stranded_file_leaves_the_new_file_free_to_go_out() {
    let p = pass();
    let by = format!(".brain-rename-{}", FILE.hex());
    died_moving(&p, &by);
    p.write(&by, "mine\n");
    p.write("a.md", "new\n");
    p.arrive(vec![]);
    assert!(p.state.file(LOG, FILE).unwrap().is_none());
    assert_eq!(p.read("a (2).md"), "mine\n");
    let sent: Vec<_> = p.changes().into_iter().map(|c| (c.path, c.base)).collect();
    assert_eq!(sent, [("a (2).md".into(), None), ("a.md".into(), None)]);
}
