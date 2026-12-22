//! What changes in the folder while an add waits or writes, and what it finds there that is no
//! plain file.

use super::*;
use crate::import::link_dir;

/// An add of a reference memory called `name`, stopped at the gate `var`. It goes on once the
/// file returned is removed.
fn stopped(h: &Home, folder: &Path, name: &str, var: &str) -> (Child, PathBuf) {
    let gate = h.home.path().join("gate");
    let waiting = gate.with_extension("waiting");
    fs::write(&gate, "").unwrap();
    let mut child = started(h, folder, name, &[], &[(var, &*gate)]);
    child.stdin.take().unwrap().write_all(b"x").unwrap();
    until("the add at its gate", &mut child, |_| waiting.exists());
    (child, waiting)
}

/// Lets the add go on, and gives what it complained of.
fn refusal((child, waiting): (Child, PathBuf)) -> String {
    fs::remove_file(waiting).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success(), "{out:?}");
    String::from_utf8(out.stderr).unwrap()
}

#[test]
fn a_project_left_out_while_the_add_waits_gets_no_memory() {
    let h = home();
    let work = tempfile::tempdir().unwrap();
    let (_projects, dir) = project_of(work.path());
    let add = stopped(&h, &dir, "x", "BRAIN_TEST_ADD_LOCK_GATE");
    h.run(&["transcripts", "skip", work.path().to_str().unwrap()]);
    let why = refusal(add);
    assert!(why.contains("left out"), "{why}");
    assert!(!dir.join("x.md").exists());
}

#[test]
fn a_project_or_folder_swapped_for_a_link_while_the_add_waits_gets_no_memory() {
    for (up, says) in [
        (0, "the folder is a link"),
        (1, "the project's folder is a link"),
    ] {
        let h = home();
        let folder = Folder::routed();
        let dir = folder.dir();
        let at = dir.ancestors().nth(up).unwrap();
        let moved = folder.root.path().join("elsewhere");
        let add = stopped(&h, &dir, "x", "BRAIN_TEST_ADD_LOCK_GATE");
        fs::rename(at, &moved).unwrap();
        link_dir(&moved, at);
        let why = refusal(add);
        assert!(why.contains(says), "{why}");
        assert!(!dir.join("x.md").exists());
    }
}

#[cfg(unix)]
#[test]
fn a_pipe_in_the_folder_does_not_hold_an_add() {
    let h = home();
    let folder = Folder::routed();
    let pipe = |name: &str| {
        let made = std::process::Command::new("mkfifo")
            .arg(folder.dir().join(name))
            .status();
        assert!(made.unwrap().success());
    };
    let add = |name: &str| {
        let mut child = started(&h, &folder.dir(), name, &[], &[]);
        child.stdin.take().unwrap().write_all(b"x").unwrap();
        until("the end of the add", &mut child, |c| {
            c.try_wait().unwrap().is_some()
        });
        let out = child.wait_with_output().unwrap();
        let why = String::from_utf8(out.stderr).unwrap();
        (out.status.success(), why)
    };
    pipe("pipe.md");
    let (ok, why) = add("other");
    assert!(ok, "{why}");
    let (ok, why) = add("pipe");
    assert!(!ok);
    assert!(why.contains("pipe.md: it covers this already"), "{why}");
    pipe("_index_user.md");
    let (ok, why) = add("third");
    assert!(!ok);
    assert!(
        why.contains("_index_user.md: an index that cannot be read"),
        "{why}"
    );
}

#[test]
fn a_file_over_the_note_limit_is_not_read_and_keeps_its_name() {
    let h = home();
    let folder = Folder::routed();
    let big = |name: &str, text: &str| {
        let path = folder.dir().join(name);
        fs::write(&path, text).unwrap();
        let file = fs::File::options().write(true).open(path).unwrap();
        file.set_len(brain_note::MAX_NOTE_BYTES + 1).unwrap();
    };
    let add = |name, description| run_as(&h, &folder, "reference", name, description, "x", &[]);
    big("big.md", "---\nname: big\ndescription: the same\n---\nx\n");
    // The import does not copy it, so what it says covers nothing.
    let (ok, _, why) = add("other", "the same");
    assert!(ok, "{why}");
    let (ok, _, why) = add("big", "another");
    assert!(!ok);
    assert!(why.contains("big.md: it covers this already"), "{why}");
    big("_index_user.md", "# People\n");
    let (ok, _, why) = add("third", "third");
    assert!(!ok);
    assert!(
        why.contains("_index_user.md: an index that cannot be read"),
        "{why}"
    );
}

#[test]
fn only_a_file_with_a_stamp_is_finished_and_the_add_says_it_did_that() {
    let h = home();
    let folder = Folder::routed();
    let path = folder.dir().join("cut.md");
    let left = "---\nname: \"cut\"\ndescription: \"cut\"\nmetadata:\n  type: reference\n  modified: 2026-01-01T10:00:00Z\n---\n\nx\n";
    let add = || run_as(&h, &folder, "reference", "cut", "cut", "x", &[]);
    fs::write(
        &path,
        left.replace("  modified: 2026-01-01T10:00:00Z\n", ""),
    )
    .unwrap();
    let (ok, _, why) = add();
    assert!(!ok, "a file brain did not write was taken for one it did");
    assert!(why.contains("cut.md: it covers this already"), "{why}");
    fs::write(&path, left).unwrap();
    let (ok, said, why) = add();
    assert!(ok, "{why}");
    assert!(!said.contains("wrote"), "{said}");
    assert!(said.contains("cut.md was there"), "{said}");
}

// Other systems take no such name.
#[cfg(target_os = "linux")]
#[test]
fn an_index_whose_name_cannot_be_read_stops_the_add() {
    use std::os::unix::ffi::OsStrExt as _;

    let h = home();
    let folder = Folder::routed();
    let named = |bytes: &[u8]| folder.dir().join(std::ffi::OsStr::from_bytes(bytes));
    let add = |name| run_as(&h, &folder, "reference", name, name, "x", &[]);
    // A memory of such a name is no index, and its name is never the new one's.
    fs::write(named(b"caf\xe9.md"), "x").unwrap();
    let (ok, _, why) = add("one");
    assert!(ok, "{why}");
    fs::write(named(b"_index_caf\xe9.md"), "- [two](two.md): two\n").unwrap();
    let (ok, _, why) = add("two");
    assert!(!ok);
    assert!(why.contains("is not UTF-8"), "{why}");
}

#[test]
fn a_new_file_someone_else_changed_is_not_taken_back() {
    let h = home();
    let folder = Folder::routed();
    let index = folder.dir().join("_index_reference.md");
    let add = stopped(&h, &folder.dir(), "x", "BRAIN_TEST_ADD_PAIR_GATE");
    fs::write(folder.dir().join("x.md"), "Words of a session.\n").unwrap();
    fs::write(&index, "# Gotchas, saved again\n").unwrap();
    let why = refusal(add);
    assert!(why.contains("nothing was added"), "{why}");
    assert!(
        why.contains("x.md could not be removed: it changed"),
        "{why}"
    );
    assert_eq!(folder.read("x.md"), "Words of a session.\n");
    assert_eq!(
        folder.read("_index_reference.md"),
        "# Gotchas, saved again\n"
    );
}

#[test]
fn a_new_file_that_is_gone_already_is_no_failure_to_take_it_back() {
    let h = home();
    let folder = Folder::routed();
    let add = stopped(&h, &folder.dir(), "x", "BRAIN_TEST_ADD_PAIR_GATE");
    fs::remove_file(folder.dir().join("x.md")).unwrap();
    let index = folder.dir().join("_index_reference.md");
    fs::write(index, "# Gotchas, saved again\n").unwrap();
    let why = refusal(add);
    assert!(why.contains("nothing was added"), "{why}");
    assert!(!why.contains("could not be removed"), "{why}");
    assert!(!folder.dir().join("x.md").exists());
}

#[test]
fn a_folder_or_a_long_file_in_the_new_files_place_is_not_taken_back() {
    for long in [false, true] {
        let h = home();
        let folder = Folder::routed();
        let add = stopped(&h, &folder.dir(), "x", "BRAIN_TEST_ADD_PAIR_GATE");
        let path = folder.dir().join("x.md");
        fs::remove_file(&path).unwrap();
        if long {
            fs::write(&path, vec![b'x'; brain_note::MAX_NOTE_BYTES as usize + 1]).unwrap();
        } else {
            fs::create_dir(&path).unwrap();
        }
        let index = folder.dir().join("_index_reference.md");
        fs::write(index, "# Gotchas, saved again\n").unwrap();
        let why = refusal(add);
        assert!(why.contains("nothing was added"), "{why}");
        assert!(
            why.contains("x.md could not be removed: not a plain file"),
            "{why}"
        );
        assert!(path.exists());
    }
}

#[cfg(unix)]
#[test]
fn a_link_or_a_pipe_in_the_new_files_place_is_not_taken_back() {
    for pipe in [false, true] {
        let h = home();
        let folder = Folder::routed();
        let (mut child, waiting) = stopped(&h, &folder.dir(), "x", "BRAIN_TEST_ADD_PAIR_GATE");
        let path = folder.dir().join("x.md");
        if pipe {
            fs::remove_file(&path).unwrap();
            let made = std::process::Command::new("mkfifo").arg(&path).status();
            assert!(made.unwrap().success());
        } else {
            // It leads to the very words the add wrote.
            let real = folder.root.path().join("real.md");
            fs::rename(&path, &real).unwrap();
            std::os::unix::fs::symlink(&real, &path).unwrap();
        }
        let index = folder.dir().join("_index_reference.md");
        fs::write(index, "# Gotchas, saved again\n").unwrap();
        fs::remove_file(waiting).unwrap();
        until("the end of the add", &mut child, |c| {
            c.try_wait().unwrap().is_some()
        });
        let out = child.wait_with_output().unwrap();
        let why = String::from_utf8(out.stderr).unwrap();
        assert!(
            why.contains("x.md could not be removed: not a plain file"),
            "{why}"
        );
        assert!(fs::symlink_metadata(&path).is_ok());
    }
}

#[test]
fn an_index_a_line_would_take_past_the_note_limit_gets_none() {
    let h = home();
    let folder = Folder::routed();
    let index = folder.dir().join("_index_reference.md");
    let of = |bytes: usize| format!("# Gotchas\n{}\n", "x".repeat(bytes - "# Gotchas\n\n".len()));
    let most = brain_note::MAX_NOTE_BYTES as usize;
    let full = of(most - 10);
    fs::write(&index, &full).unwrap();
    let add = || run_as(&h, &folder, "reference", "x", "x", "x", &[]);
    let (ok, _, why) = add();
    assert!(!ok, "every later add in the folder would fail");
    assert!(why.contains("_index_reference.md: "), "{why}");
    assert!(why.contains("over 2 MiB"), "{why}");
    assert!(!folder.dir().join("x.md").exists());
    assert!(fs::read_to_string(&index).unwrap() == full);
    fs::write(&index, of(most - 100)).unwrap();
    let (ok, _, why) = add();
    assert!(ok, "{why}");
}

#[test]
fn a_hidden_file_covers_nothing() {
    let h = home();
    let folder = Folder::routed();
    let hidden = "---\nname: draft\ndescription: the same\n---\nx\n";
    fs::write(folder.dir().join(".draft.md"), hidden).unwrap();
    let (ok, _, why) = run_as(&h, &folder, "reference", "x", "the same", "x", &[]);
    assert!(ok, "{why}");
}

#[cfg(unix)]
#[test]
fn an_add_before_setup_makes_the_data_folder_private() {
    use std::os::unix::fs::PermissionsExt as _;

    let h = Home::new();
    let data = h.home.path().join("data");
    assert!(!data.exists());
    let folder = Folder::routed();
    let (ok, _, why) = run_as(&h, &folder, "reference", "x", "x", "x", &[]);
    assert!(ok, "{why}");
    let mode = fs::metadata(data).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);
}

#[test]
fn a_line_break_of_unicode_or_a_title_that_ends_in_a_backslash_is_refused() {
    let h = home();
    let folder = Folder::routed();
    let before = folder.files();
    for (title, description, says) in [
        ("one\u{2028}two", "x", "the title is one line"),
        ("x", "one\u{2029}two", "the description is one line"),
        ("C:\\", "x", "end in a backslash"),
    ] {
        let (ok, why) = titled(&h, &folder, "x", title, description);
        assert!(!ok, "{title:?} {description:?}");
        assert!(why.contains(says), "{why}");
        assert_eq!(folder.files(), before);
    }
    let (ok, why) = titled(&h, &folder, "x", "C:\\kiln", "x");
    assert!(ok, "{why}");
}

#[test]
fn a_tab_before_a_link_or_a_question_mark_after_it_hides_nothing() {
    let h = home();
    let folder = Folder::routed();
    for link in ["[T](\ttabs.md)", "[T](tabs.md?plain=1)"] {
        let index = format!("# Gotchas\n- {link}: about tabs\n");
        fs::write(folder.dir().join("_index_user.md"), index).unwrap();
        let (ok, _, why) = run_as(&h, &folder, "reference", "tabs", "tabs", "x", &[]);
        assert!(!ok, "{link}");
        assert!(why.contains("pointing at tabs.md"), "{link}: {why}");
    }
}

#[test]
fn the_choices_show_each_first_line_as_written() {
    let h = home();
    let folder = Folder::routed();
    let index = folder.dir().join("_index_feedback_design.md");
    fs::write(index, "  ## Rules for UI and Mockups\n").unwrap();
    let why = refused(&h, &folder, "x", "x", "x", &[]);
    assert!(
        why.contains("_index_feedback_design.md (Rules for UI and Mockups)"),
        "{why}"
    );
}
