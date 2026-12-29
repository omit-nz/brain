//! One file that cannot be written, moved or archived holds nothing else, in either direction.

use std::fs;

use brain_seal::ActorKind;
use brain_sync::folder::{Excluded, Why};
use brain_wire::Id;

use crate::pass::{Pass, deleted, moved, pass, put, sha};
use crate::support::{FILE, FILE_2, LOG};

const FILE_3: Id = Id([30; 16]);

/// How many files wait.
fn waits(p: &Pass) -> usize {
    p.state.waiting(LOG).unwrap().len()
}

fn sent(p: &Pass) -> Vec<String> {
    p.changes().into_iter().map(|c| c.path).collect()
}

/// A folder where a note should go: nothing can be written there, on any system.
fn taken(p: &Pass, path: &str) {
    fs::create_dir_all(p.folder.join(path)).unwrap();
}

fn free(p: &Pass, path: &str) {
    fs::remove_dir(p.folder.join(path)).unwrap();
}

#[test]
fn a_note_that_cannot_be_written_waits_and_the_rest_goes_both_ways() {
    let p = pass();
    taken(&p, "stuck.md");
    let got = p.arrive(vec![
        put(2, FILE, "stuck.md", "one\n"),
        put(3, FILE_2, "b.md", "two\n"),
    ]);
    assert_eq!(got.left_out.len(), 1);
    assert_eq!(got.left_out[0].why, Why::CannotWrite);
    assert_eq!(p.read("b.md"), "two\n");
    assert_eq!(p.state.cursor(LOG).unwrap(), 3);
    p.write("mine.md", "mine\n");
    assert_eq!(sent(&p), ["mine.md"]);

    // Named again for as long as it waits, and written with nothing new from the relay.
    assert_eq!(p.arrive(vec![]).left_out.len(), 1);
    free(&p, "stuck.md");
    assert_eq!(p.arrive(vec![]).left_out, []);
    assert_eq!(p.read("stuck.md"), "one\n");
    assert_eq!(waits(&p), 0);
    assert_eq!(sent(&p), ["mine.md"]);
}

#[cfg(unix)]
#[test]
fn a_path_longer_than_the_system_takes_holds_nothing() {
    let p = pass();
    let long = format!("{}a.md", format!("{}/", "n".repeat(200)).repeat(25));
    p.arrive(vec![
        put(2, FILE, &long, "one\n"),
        put(3, FILE_2, "b.md", "two\n"),
    ]);
    p.write("b.md", "mine\n");
    assert_eq!(sent(&p), ["b.md"]);
    // Its owner deletes it, and nothing waits any more.
    p.arrive(vec![deleted(4, FILE)]);
    assert_eq!(waits(&p), 0);
}

#[test]
fn a_note_and_a_folder_of_one_name_in_one_pull_hold_nothing() {
    for folder_first in [true, false] {
        let p = pass();
        let (a, b) = match folder_first {
            true => ("a.md/b.md", "a.md"),
            false => ("a.md", "a.md/b.md"),
        };
        p.arrive(vec![
            put(2, FILE, a, "one\n"),
            put(3, FILE_2, b, "two\n"),
            put(4, FILE_3, "c.md", "three\n"),
        ]);
        assert_eq!(p.read("c.md"), "three\n");
        assert_eq!(waits(&p), 1);
        p.write("mine.md", "mine\n");
        assert_eq!(sent(&p), ["mine.md"]);
    }
}

#[test]
fn what_waits_takes_what_the_log_says_after_it() {
    let p = pass();
    taken(&p, "a.md");
    p.arrive(vec![put(2, FILE, "a.md", "one\n")]);
    // Only moved now, so it goes with the text that waited.
    p.arrive(vec![moved(3, FILE, "b.md")]);
    assert_eq!(p.read("b.md"), "one\n");
    assert_eq!(waits(&p), 0);

    p.arrive(vec![put(4, FILE_2, "a.md", "old\n")]);
    p.arrive(vec![put(5, FILE_2, "a.md", "new\n")]);
    free(&p, "a.md");
    p.arrive(vec![]);
    assert_eq!(p.read("a.md"), "new\n");
}

#[cfg(unix)]
#[test]
fn an_edit_of_a_note_whose_newer_version_waits_is_not_sent_over_it() {
    use std::os::unix::fs::PermissionsExt;
    let p = pass();
    p.arrive(vec![put(2, FILE, "s/a.md", "old\n")]);
    let folder = p.folder.join("s");
    let mode = |m| fs::set_permissions(&folder, fs::Permissions::from_mode(m)).unwrap();
    mode(0o500);
    // As root the folder takes the write and there is nothing to see.
    if fs::write(folder.join("probe"), "").is_ok() {
        return;
    }
    p.arrive(vec![put(3, FILE, "s/a.md", "theirs\n")]);
    fs::write(folder.join("a.md"), "mine\n").unwrap();
    assert_eq!(sent(&p), Vec::<String>::new());

    mode(0o700);
    let got = p.arrive(vec![]);
    assert_eq!(p.read("s/a.md"), "theirs\n");
    let copy = got.conflicts[0].copy.to_str().unwrap();
    assert_eq!(p.read(copy), "mine\n");
    assert_eq!(sent(&p), [copy]);
}

/// The new version goes to a name that is taken, so the file is still at its old one.
#[test]
fn neither_an_edit_nor_a_delete_goes_out_over_a_version_that_waits() {
    let stuck = || {
        let p = pass();
        p.arrive(vec![put(2, FILE, "a.md", "old\n")]);
        taken(&p, "b.md");
        p.arrive(vec![put(3, FILE, "b.md", "theirs\n")]);
        assert_eq!(p.read("a.md"), "old\n");
        p
    };
    let p = stuck();
    p.write("a.md", "mine\n");
    assert_eq!(p.changes(), []);
    free(&p, "b.md");
    p.arrive(vec![]);
    assert_eq!(p.read("b.md"), "theirs\n");
    assert_eq!(p.read("a.md"), "mine\n");

    let p = stuck();
    fs::remove_file(p.folder.join("a.md")).unwrap();
    assert_eq!(p.changes(), []);
    free(&p, "b.md");
    p.arrive(vec![]);
    assert_eq!(p.files(), ["b.md"]);
}

/// The log has that name for the note that waits, so a new one here is given another.
#[test]
fn a_new_note_does_not_take_the_name_of_one_that_waits() {
    let p = pass();
    taken(&p, "a.md");
    p.arrive(vec![put(2, FILE, "a.md", "theirs\n")]);
    free(&p, "a.md");
    p.write("a.md", "mine\n");
    assert_eq!(sent(&p), ["a (2).md"]);
    p.arrive(vec![]);
    assert_eq!(p.read("a.md"), "theirs\n");
    assert_eq!(p.read("a (2).md"), "mine\n");
}

#[test]
fn a_log_or_folder_forgotten_leaves_no_text_that_waited() {
    let p = pass();
    taken(&p, "a.md");
    p.arrive(vec![put(2, FILE, "a.md", "theirs\n")]);
    p.state.forget_files(LOG).unwrap();
    assert_eq!(waits(&p), 0);

    let p = pass();
    taken(&p, "a.md");
    p.arrive(vec![put(2, FILE, "a.md", "theirs\n")]);
    p.state.forget_log(LOG).unwrap();
    assert_eq!(waits(&p), 0);
}

/// A version 0 row is at a name an arriving note takes, and its own name is too long to number.
#[test]
fn a_file_that_cannot_step_aside_holds_no_other() {
    let p = pass();
    let long = format!("{}.md", "n".repeat(250));
    p.arrive(vec![put(2, FILE, &long, "one\n")]);
    p.write(&long, "mine\n");
    p.arrive(vec![
        deleted(3, FILE),
        put(4, FILE_2, &long, "two\n"),
        put(5, FILE_3, "c.md", "three\n"),
    ]);
    assert_eq!(p.state.cursor(LOG).unwrap(), 5);
    assert_eq!(p.read("c.md"), "three\n");
    assert_eq!(p.read(&long), "mine\n");
    assert_eq!(waits(&p), 1);
    // The name is the waiting note's now, so this one is not sent under it, and is named.
    let found = p.changed();
    assert_eq!(found.changes, []);
    assert_eq!(found.left_out[0].path.to_str(), Some(long.as_str()));
    // And the next pull goes on too.
    p.arrive(vec![put(6, FILE_3, "c.md", "four\n")]);
    assert_eq!(p.read("c.md"), "four\n");
    // Renamed by the person, theirs goes out and the note that waited is written.
    fs::rename(p.folder.join(&long), p.folder.join("mine.md")).unwrap();
    assert_eq!(sent(&p), ["mine.md"]);
    p.arrive(vec![]);
    assert_eq!(p.read(&long), "two\n");
    assert_eq!(waits(&p), 0);
}

/// The mark goes with the file to its new name, or a push that fails would lose who wrote it.
#[test]
fn a_note_stepped_aside_before_it_is_sent_keeps_its_agents_mark() {
    let p = pass();
    taken(&p, "a.md");
    p.arrive(vec![put(2, FILE, "a.md", "theirs\n")]);
    free(&p, "a.md");
    p.write("a.md", "mine\n");
    p.state
        .record_agent_write("team/a.md", sha("mine\n"))
        .unwrap();
    for _ in 0..2 {
        let found = p.changes();
        assert_eq!(found[0].path, "a (2).md");
        assert_eq!(found[0].actor, ActorKind::Agent);
    }
}

const PRIVATE: &str = "---\nvisibility: private\ntitle: Plan\n---\nbody\nmy own words\n";

/// The mark works only at the very top, so a line put above it would switch it off in a merge.
#[test]
fn a_note_made_private_here_is_never_merged_and_never_sent() {
    let shared = "---\ntitle: Plan\n---\nbody\n";
    for (base, theirs, mine) in [
        (shared, format!("\n{shared}"), PRIVATE),
        ("", "their words\n".into(), PRIVATE),
    ] {
        let p = pass();
        p.arrive(vec![put(2, FILE, "a.md", base)]);
        p.write("a.md", mine);
        let got = p.arrive(vec![put(3, FILE, "a.md", &theirs)]);
        for change in p.changes() {
            let body = String::from_utf8(change.body.unwrap_or_default()).unwrap();
            assert!(!body.contains("my own words"), "{body}");
        }
        assert_eq!(p.read(got.conflicts[0].copy.to_str().unwrap()), mine);
        assert_eq!(p.read("a.md"), theirs);
    }
}

#[test]
fn a_note_a_filter_holds_is_never_merged_and_never_sent() {
    let p = pass();
    p.arrive(vec![put(2, FILE, "a.md", "one\n")]);
    let mine = "one\nmine #no-ai\n";
    p.write("a.md", mine);
    let got = p.arrive(vec![put(3, FILE, "a.md", "one\ntheirs\n")]);
    assert_eq!(p.changes(), []);
    assert_eq!(p.read(got.conflicts[0].copy.to_str().unwrap()), mine);
    assert_eq!(p.read("a.md"), "one\ntheirs\n");
}

/// On a disk that ignores case the folder keeps the spelling that was there first.
#[test]
fn a_folder_spelled_in_another_case_sends_no_move() {
    let p = pass();
    p.arrive(vec![
        put(2, FILE, "docs/a.md", "one\n"),
        put(3, FILE_2, "Docs/b.md", "two\n"),
    ]);
    assert_eq!(p.changes(), []);
    if !p.folder.join("DOCS").exists() {
        return;
    }
    fs::rename(p.folder.join("docs"), p.folder.join("DOCS")).unwrap();
    assert_eq!(p.changes(), []);
    p.arrive(vec![moved(4, FILE, "dOcS/a.md")]);
    assert_eq!(p.changes(), []);
    // An edit goes out under the name the log has.
    p.write("docs/b.md", "mine\n");
    assert_eq!(sent(&p), ["Docs/b.md"]);
}

#[test]
fn a_note_that_is_left_out_moves_no_note_here() {
    let p = pass();
    p.write("private/secret.md", "mine\n");
    let got = p.arrive(vec![put(2, FILE, "private/SECRET.md", "theirs\n")]);
    assert_eq!(got.left_out[0].why, Why::Excluded(Excluded::Private));
    assert_eq!(p.files(), ["private/secret.md"]);
    assert_eq!(p.read("private/secret.md"), "mine\n");
}

/// What a changed client sent last is no path at all, so the version before it stands.
#[test]
fn a_version_with_a_path_no_folder_can_hold_replaces_nothing() {
    let p = pass();
    let got = p.arrive(vec![
        put(2, FILE, "a.md", "good\n"),
        put(3, FILE, "../a.md", "bad\n"),
    ]);
    assert_eq!(p.read("a.md"), "good\n");
    assert_eq!(got.left_out[0].why, Why::Excluded(Excluded::Outside));
    assert_eq!(p.changes(), []);
}

/// A folder that is away keeps its place: another log there would send the notes of one to the
/// people of the other.
#[test]
fn a_folder_that_is_away_is_given_to_no_other_log() {
    let p = pass();
    fs::remove_dir(&p.folder).unwrap();
    let other = Id([77; 16]);
    let root = p.folder.parent().unwrap();
    for path in [root.join("team"), root.join("Team/sub"), root.to_path_buf()] {
        assert!(p.state.is_taken(other, &path).unwrap());
        assert!(p.state.set_folder(other, &path).is_err());
    }
    p.state.set_folder(other, &root.join("team 2")).unwrap();
    p.state.set_folder(LOG, &p.folder).unwrap();
}
