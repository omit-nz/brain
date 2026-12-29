//! A teammate's changes written into the folder.

use std::fs;
use std::path::Path;
use std::time::Duration;

use brain_platform::fs::set_modified;
use brain_sync::Origin;
use brain_sync::folder::{Excluded, FolderError, Why, apply};
use brain_wire::Id;

use crate::pass::{Pass, deleted, moved, pass, pulled, put};
use crate::support::{FILE, FILE_2, LOG};

fn origin(p: &Pass, file: Id) -> Origin {
    p.state.file(LOG, file).unwrap().unwrap().origin
}

#[test]
fn a_first_pull_writes_the_files_as_received_and_moves_the_cursor() {
    let p = pass();
    p.arrive(vec![
        put(1, FILE, "a.md", "a\n"),
        put(2, FILE_2, "s/b.md", "b\n"),
    ]);
    assert_eq!(p.read("a.md"), "a\n");
    assert_eq!(p.read("s/b.md"), "b\n");
    assert_eq!(origin(&p, FILE), Origin::Received);
    assert_eq!(p.state.cursor(LOG).unwrap(), 2);
    assert!(p.changes().is_empty());
}

/// The index tells a changed file by its size and time, so a time of the sender's would leave what
/// it knew of the old text standing over the new one.
#[test]
fn a_file_that_arrives_has_the_time_it_was_written_here() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "one\n")]);
    let written = |name| {
        fs::metadata(p.folder.join(name))
            .unwrap()
            .modified()
            .unwrap()
    };
    let hour = Duration::from_secs(3600);
    let old = written("a.md") - hour;
    set_modified(&p.folder, Path::new("a.md"), old).unwrap();
    p.arrive(vec![
        put(2, FILE, "a.md", "two\n"),
        put(3, FILE_2, "b.md", "new\n"),
    ]);
    for name in ["a.md", "b.md"] {
        assert!(written(name) > old + hour / 2, "{name}");
    }
}

#[test]
fn only_a_files_last_change_is_written() {
    let p = pass();
    p.arrive(vec![
        put(1, FILE, "a.md", "one\n"),
        put(2, FILE, "a.md", "two\n"),
        moved(3, FILE, "b.md"),
    ]);
    assert_eq!(p.files(), ["b.md"]);
    assert_eq!(p.read("b.md"), "two\n");
}

#[test]
fn a_teammates_delete_archives() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "a\n")]);
    p.arrive(vec![deleted(2, FILE)]);
    assert!(p.files().is_empty());
    let kept = p.vault.root.join("_archive/team/a.md");
    assert_eq!(fs::read_to_string(kept).unwrap(), "a\n");
    assert!(
        p.state.file(LOG, FILE).unwrap().is_none(),
        "merge base and all"
    );
    assert!(p.changes().is_empty());
}

#[test]
fn an_edit_outlives_a_teammates_delete() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "a\n")]);
    p.write("a.md", "edited\n");
    p.arrive(vec![deleted(2, FILE)]);
    assert_eq!(p.read("a.md"), "edited\n");
    let found = p.changes();
    assert_eq!((found[0].base, found[0].path.as_str()), (None, "a.md"));
    assert_ne!(found[0].file, FILE);
}

#[test]
fn an_adopted_file_is_local() {
    let p = pass();
    p.write("a.md", "same\n");
    let got = p.arrive(vec![put(1, FILE, "a.md", "same\n")]);
    assert!(got.conflicts.is_empty());
    assert_eq!(origin(&p, FILE), Origin::Local);
}

/// The person's text is in the copy. The bytes at the name are the teammate's.
#[test]
fn a_note_that_arrives_over_ones_own_of_its_name_is_received() {
    let p = pass();
    p.write("a.md", "mine\n");
    let got = p.arrive(vec![put(1, FILE, "a.md", "theirs\n")]);
    assert_eq!(got.conflicts.len(), 1);
    assert_eq!(origin(&p, FILE), Origin::Received);
    assert_eq!(p.read("a.md"), "theirs\n");
}

#[test]
fn a_put_arriving_in_an_emptied_folder_is_not_written() {
    let p = pass();
    p.arrive(vec![
        put(1, FILE, "a.md", "a\n"),
        put(2, FILE_2, "b.md", "b\n"),
    ]);
    fs::remove_file(p.folder.join("a.md")).unwrap();
    fs::remove_file(p.folder.join("b.md")).unwrap();
    let news = pulled(vec![put(3, FILE, "a.md", "newer\n")]);
    let head = brain_wire::Head {
        seq: 3,
        hash: [1; 32],
    };
    p.state.raise_high_water(LOG, head).unwrap();
    let got = apply(&p.state, &p.vault, &p.folder, LOG, &news, &p.here);
    assert!(matches!(got, Err(FolderError::Away)), "{got:?}");
    assert!(p.files().is_empty(), "{:?}", p.files());
    assert_eq!(p.state.cursor(LOG).unwrap(), 2);
}

/// What waits is not tried either: the pull that is held says nothing of the folder.
#[test]
fn a_held_pull_tries_nothing_that_waits() {
    let p = pass();
    fs::create_dir(p.folder.join("a.md")).unwrap();
    p.arrive(vec![put(2, FILE, "a.md", "one\n")]);
    fs::remove_dir(p.folder.join("a.md")).unwrap();
    let mut held = pulled(vec![]);
    (held.held, held.cursor) = (true, 2);
    apply(&p.state, &p.vault, &p.folder, LOG, &held, &p.here).unwrap();
    assert!(p.files().is_empty(), "{:?}", p.files());
}

#[test]
fn nothing_is_written_while_a_wipe_of_the_folder_runs() {
    let p = pass();
    p.state.start_wipe(LOG, 1).unwrap();
    let news = pulled(vec![put(1, FILE, "a.md", "one\n")]);
    let got = apply(&p.state, &p.vault, &p.folder, LOG, &news, &p.here);
    assert!(got.is_err(), "{got:?}");
    assert!(p.files().is_empty(), "{:?}", p.files());
}

#[test]
fn an_excluded_path_is_never_written() {
    let p = pass();
    let secret = format!("key {}{}", "AKIA", "Q".repeat(16));
    let over = "a".repeat((1 << 20) + 1);
    let cases = [
        ("big.md", over.as_str(), Excluded::TooLarge),
        ("_archive/a.md", "x", Excluded::Underscore),
        (".hidden.md", "x", Excluded::Hidden),
        (".git/a.md", "x", Excluded::Hidden),
        ("_drafts/a.md", "x", Excluded::Underscore),
        ("saved/a.md", "x", Excluded::SaveFolder),
        ("inbox/a.md", "x", Excluded::Inbox),
        ("deep/private/a.md", "x", Excluded::Private),
        (
            "says.md",
            "---\nvisibility: private\n---\nx\n",
            Excluded::VisibilityPrivate,
        ),
        ("secret.md", secret.as_str(), Excluded::HoldsSecret),
    ];
    for (n, (path, body, why)) in cases.into_iter().enumerate() {
        let seq = n as u64 + 1;
        let got = p.arrive(vec![put(seq, Id([20 + n as u8; 16]), path, body)]);
        assert_eq!(got.left_out.len(), 1, "{path}");
        assert_eq!(got.left_out[0].why, Why::Excluded(why), "{path}");
        assert_eq!(p.state.cursor(LOG).unwrap(), seq, "it holds nothing back");
    }
    assert!(p.files().is_empty());
}

#[test]
fn a_path_from_a_teammate_cannot_leave_the_folder() {
    let p = pass();
    for (n, path) in ["../a.md", "/a.md", "s/../../a.md", ".git/a.md", "s/.a.md"]
        .into_iter()
        .enumerate()
    {
        p.arrive(vec![put(n as u64 + 1, Id([20 + n as u8; 16]), path, "x")]);
    }
    #[cfg(unix)]
    {
        let outside = p.dir.path().join("outside");
        fs::create_dir(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, p.folder.join("linked")).unwrap();
        p.arrive(vec![put(9, FILE, "linked/a.md", "x")]);
        assert_eq!(fs::read_dir(outside).unwrap().count(), 0);
        fs::remove_file(p.folder.join("linked")).unwrap();
    }
    assert!(p.files().is_empty());
    assert!(!p.vault.root.join("a.md").exists());
}

#[test]
fn a_held_pull_writes_nothing_and_a_missing_folder_is_away() {
    let p = pass();
    let mut held = pulled(vec![]);
    held.held = true;
    let got = apply(&p.state, &p.vault, &p.folder, LOG, &held, &p.here).unwrap();
    assert!(got.conflicts.is_empty());
    fs::remove_dir(&p.folder).unwrap();
    let got = apply(&p.state, &p.vault, &p.folder, LOG, &held, &p.here);
    assert!(matches!(got, Err(FolderError::Away)));
}

#[test]
fn a_synced_copy_edited_removed_restored_or_moved_here_goes_back_out() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "a\n")]);
    p.write("a.md", "edited\n");
    assert_eq!(p.changes()[0].base, Some(1));
    fs::remove_file(p.folder.join("a.md")).unwrap();
    assert!(p.changes()[0].body.is_none());
    p.write("a.md", "a\n");
    assert!(p.changes().is_empty());
    fs::rename(p.folder.join("a.md"), p.folder.join("b.md")).unwrap();
    assert!(p.changes()[0].moved);
}

#[test]
fn a_file_put_then_moved_in_one_pull_keeps_its_body() {
    let p = pass();
    p.arrive(vec![
        put(1, FILE, "a.md", "body\n"),
        moved(2, FILE, "s/b.md"),
    ]);
    assert_eq!(p.files(), ["s/b.md"]);
    assert_eq!(p.read("s/b.md"), "body\n");
    assert_eq!(p.state.file(LOG, FILE).unwrap().unwrap().version, 2);
}
