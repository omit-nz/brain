//! What a folder pass finds to send, and what it will not.

use std::fs;
use std::path::Path;

use brain_seal::ActorKind;
use brain_sync::folder::{Excluded, FolderError, Judged, LeftOut, Why, local_changes};
use brain_sync::{Intent, Local, Origin};
use brain_wire::Id;

use crate::pass::{Pass, pass, sha};
use crate::support::{FILE, FILE_2, LOG};

/// A row as sync leaves it once `path` holds `body`.
pub fn synced(p: &Pass, file: Id, path: &str, body: &str, version: u64) {
    p.write(path, body);
    let row = Intent {
        file,
        path: path.into(),
        version,
        body_hash: sha(body),
        replaces_hash: None,
        body: Some(body.into()),
        origin: Origin::Received,
    };
    p.state.intend(LOG, &[row]).unwrap();
    p.state.written(LOG, &[file], None).unwrap();
}

fn left(path: &str, why: Excluded) -> LeftOut {
    LeftOut {
        path: path.into(),
        why: Why::Excluded(why),
    }
}

fn deletes(changes: &[Local]) -> usize {
    changes
        .iter()
        .filter(|c| c.body.is_none() && !c.moved)
        .count()
}

#[test]
fn a_new_an_edited_and_a_removed_file_are_each_one_change() {
    let p = pass();
    synced(&p, FILE, "edited.md", "one\n", 3);
    synced(&p, FILE_2, "gone.md", "two\n", 4);
    p.write("edited.md", "one and more\n");
    fs::remove_file(p.folder.join("gone.md")).unwrap();
    p.write("sub/new.md", "new\n");
    let found = p.changes();
    let seen: Vec<_> = found
        .iter()
        .map(|c| (c.path.as_str(), c.base, c.body.is_some(), c.moved))
        .collect();
    assert_eq!(
        seen,
        [
            ("edited.md", Some(3), true, false),
            ("gone.md", Some(4), false, false),
            ("sub/new.md", None, true, false),
        ]
    );
    assert_eq!(found[0].file, FILE);
}

#[test]
fn a_file_sync_wrote_and_nobody_touched_sends_nothing() {
    let p = pass();
    synced(&p, FILE, "a.md", "a\n", 1);
    assert!(p.changes().is_empty());
}

#[test]
fn excluded_files_are_never_sealed() {
    let p = pass();
    let secret = format!("key {}{}", "AKIA", "Q".repeat(16));
    let over = "a".repeat((1 << 20) + 1);
    for (path, body) in [
        (".hidden.md", "x"),
        ("_drafts/a.md", "x"),
        ("saved/a.md", "x"),
        ("inbox/a.md", "x"),
        ("deep/private/a.md", "x"),
        ("says.md", "---\nvisibility: private\n---\nx\n"),
        ("secret.md", secret.as_str()),
        ("big.md", over.as_str()),
        ("../outside.md", "x"),
    ] {
        p.write(path, body);
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(p.folder.join("../outside.md"), p.folder.join("linked.md")).unwrap();
    let found = p.changed();
    assert!(found.changes.is_empty(), "{:?}", found.changes);
    for want in [
        left("saved/a.md", Excluded::SaveFolder),
        left("inbox/a.md", Excluded::Inbox),
        left("deep/private/a.md", Excluded::Private),
        left("says.md", Excluded::VisibilityPrivate),
        left("secret.md", Excluded::HoldsSecret),
        left("big.md", Excluded::TooLarge),
        #[cfg(unix)]
        left("linked.md", Excluded::Link),
    ] {
        assert!(
            found.left_out.contains(&want),
            "{want:?} {:?}",
            found.left_out
        );
    }
}

#[test]
fn a_synced_note_that_becomes_excluded_sends_nothing() {
    let p = pass();
    let secret = format!("key {}{}", "AKIA", "Q".repeat(16));
    synced(&p, FILE, "a.md", "a\n", 1);
    p.write("a.md", &secret);
    let found = p.changed();
    assert!(found.changes.is_empty());
    assert_eq!(found.left_out, [left("a.md", Excluded::HoldsSecret)]);

    p.write("a.md", &"a".repeat(3 << 20));
    let found = p.changed();
    assert!(found.changes.is_empty());
    assert_eq!(found.left_out, [left("a.md", Excluded::TooLarge)]);
}

#[cfg(unix)]
#[test]
fn a_synced_note_that_becomes_a_link_or_unreadable_sends_no_delete() {
    use std::os::unix::fs::PermissionsExt;
    let p = pass();
    synced(&p, FILE, "a.md", "a\n", 1);
    synced(&p, FILE_2, "sub/b.md", "b\n", 2);
    fs::remove_file(p.folder.join("a.md")).unwrap();
    std::os::unix::fs::symlink(p.dir.path().join("nowhere"), p.folder.join("a.md")).unwrap();
    let locked = fs::Permissions::from_mode(0o000);
    fs::set_permissions(p.folder.join("sub"), locked).unwrap();
    let found = p.changed();
    fs::set_permissions(p.folder.join("sub"), fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(deletes(&found.changes), 0, "{:?}", found.changes);
    assert!(found.left_out.iter().any(|l| l.path.ends_with("a.md")));
}

#[test]
fn a_missing_folder_is_away_and_sends_no_delete() {
    let p = pass();
    synced(&p, FILE, "a.md", "a\n", 1);
    fs::rename(&p.folder, p.vault.root.join("elsewhere")).unwrap();
    let got = local_changes(&p.state, &p.vault, &p.folder, LOG, &p.here, &|_, _| {
        Judged::Clear
    });
    assert!(matches!(got, Err(FolderError::Away)), "{got:?}");
}

#[test]
fn a_rename_is_one_move() {
    let p = pass();
    synced(&p, FILE, "a.md", "same\n", 1);
    fs::rename(p.folder.join("a.md"), p.folder.join("b.md")).unwrap();
    let found = p.changes();
    assert_eq!(found.len(), 1);
    assert_eq!(
        (
            found[0].file,
            found[0].base,
            found[0].path.as_str(),
            found[0].moved
        ),
        (FILE, Some(1), "b.md", true)
    );
    assert!(found[0].body.is_none(), "a move is not an upload");
}

#[test]
fn two_files_of_one_body_are_not_guessed_to_have_moved() {
    let p = pass();
    synced(&p, FILE, "a.md", "same\n", 1);
    synced(&p, FILE_2, "b.md", "same\n", 2);
    fs::remove_file(p.folder.join("a.md")).unwrap();
    fs::remove_file(p.folder.join("b.md")).unwrap();
    p.write("c.md", "same\n");
    let found = p.changes();
    assert_eq!(deletes(&found), 2);
    assert!(found.iter().all(|c| !c.moved));
}

#[test]
fn an_unwritten_row_is_neither_sent_nor_read_as_deleted() {
    let p = pass();
    synced(&p, FILE, "a.md", "old\n", 1);
    let next = Intent {
        file: FILE,
        path: "a.md".into(),
        version: 2,
        body_hash: sha("new\n"),
        replaces_hash: Some(sha("old\n")),
        body: Some("new\n".into()),
        origin: Origin::Received,
    };
    p.state.intend(LOG, &[next]).unwrap();
    assert!(p.changes().is_empty(), "the old text is sent to nobody");
    fs::remove_file(p.folder.join("a.md")).unwrap();
    assert!(p.changes().is_empty(), "no delete");
}

#[test]
fn a_version_0_row_is_sent_as_a_new_file_under_its_id() {
    let p = pass();
    synced(&p, FILE, "a (conflict).md", "mine\n", 0);
    let found = p.changes();
    assert_eq!((found[0].file, found[0].base), (FILE, None));
    // Its row holds its text already, and still nothing of it was ever sent.
    let found = p.changed_as(|_| Judged::NotYet);
    assert!(found.changes.is_empty());
    assert_eq!(found.left_out, [held_back("a (conflict).md", Why::NotRead)]);
}

#[test]
fn a_write_brain_made_is_labelled_an_agents() {
    let p = pass();
    p.write("a.md", "by brain\n");
    p.write("b.md", "by hand\n");
    p.state
        .record_agent_write("team/a.md", sha("by brain\n"))
        .unwrap();
    let actors: Vec<_> = p.changes().iter().map(|c| c.actor).collect();
    assert_eq!(actors, [ActorKind::Agent, ActorKind::Unrecorded]);
}

#[test]
fn nothing_is_sent_before_the_log_was_applied() {
    let p = pass();
    p.state.forget_log(LOG).unwrap();
    p.write("a.md", "a\n");
    assert!(p.changes().is_empty());
}

#[test]
fn a_folder_emptied_of_two_files_is_away() {
    let p = pass();
    synced(&p, FILE, "a.md", "a\n", 1);
    synced(&p, FILE_2, "b.md", "b\n", 1);
    fs::remove_file(p.folder.join("a.md")).unwrap();
    fs::remove_file(p.folder.join("b.md")).unwrap();
    let got = local_changes(&p.state, &p.vault, &p.folder, LOG, &p.here, &|_, _| {
        Judged::Clear
    });
    assert!(matches!(got, Err(FolderError::Away)), "{got:?}");
}

/// What a system leaves in any folder says nothing of whether the notes are there.
#[test]
fn a_folder_left_with_only_the_systems_own_files_is_away() {
    let p = pass();
    synced(&p, FILE, "a.md", "a\n", 1);
    synced(&p, FILE_2, "b.md", "b\n", 1);
    fs::remove_file(p.folder.join("a.md")).unwrap();
    fs::remove_file(p.folder.join("b.md")).unwrap();
    for name in [".DS_Store", "desktop.ini", "Thumbs.db"] {
        p.write(name, "");
    }
    // Windows takes no such name.
    #[cfg(unix)]
    p.write("Icon\r", "");
    let got = local_changes(&p.state, &p.vault, &p.folder, LOG, &p.here, &|_, _| {
        Judged::Clear
    });
    assert!(matches!(got, Err(FolderError::Away)), "{got:?}");
}

#[test]
fn a_folder_with_a_note_still_in_it_sends_the_deletes_of_the_rest() {
    let p = pass();
    for (file, path) in [(FILE, "a.md"), (FILE_2, "b.md"), (Id([30; 16]), "c.md")] {
        synced(&p, file, path, path, 1);
    }
    p.write(".DS_Store", "");
    fs::remove_file(p.folder.join("a.md")).unwrap();
    fs::remove_file(p.folder.join("b.md")).unwrap();
    assert_eq!(deletes(&p.changes()), 2);
}

/// A copy not sent yet and a row not written yet are no sign of what the folder held.
#[test]
fn only_written_notes_of_the_log_tell_an_emptied_folder() {
    for (version, written) in [(0, true), (1, false)] {
        let p = pass();
        synced(&p, FILE, "a.md", "a\n", 1);
        let other = Intent {
            file: FILE_2,
            path: "b.md".into(),
            version,
            body_hash: sha("b\n"),
            replaces_hash: None,
            body: Some("b\n".into()),
            origin: Origin::Local,
        };
        p.state.intend(LOG, &[other]).unwrap();
        if written {
            p.state.written(LOG, &[FILE_2], None).unwrap();
        }
        fs::remove_file(p.folder.join("a.md")).unwrap();
        assert_eq!(deletes(&p.changes()), 1, "{version} {written}");
    }
}

#[test]
fn a_skipped_file_beside_a_new_one_of_its_folded_name_is_not_deleted() {
    let p = pass();
    synced(&p, FILE, "a.md", "a\n", 1);
    p.write("a.md", &"a".repeat(3 << 20));
    p.write("other.md", "other\n");
    assert_eq!(deletes(&p.changes()), 0);
}

fn held_back(path: &str, why: Why) -> LeftOut {
    LeftOut {
        path: path.into(),
        why,
    }
}

#[test]
fn a_text_the_index_has_not_cleared_is_not_sent() {
    let p = pass();
    synced(&p, FILE, "edited.md", "one\n", 3);
    synced(&p, FILE_2, "same.md", "same\n", 4);
    p.write("edited.md", "one and more\n");
    p.write("new.md", "new\n");
    p.write("clear.md", "clear\n");
    let judge = |path: &Path| match path.file_name().unwrap().to_str() {
        Some("clear.md") => Judged::Clear,
        Some("edited.md") => Judged::Held,
        _ => Judged::NotYet,
    };
    let found = p.changed_as(judge);
    let sent: Vec<_> = found.changes.iter().map(|c| c.path.as_str()).collect();
    assert_eq!(sent, ["clear.md"]);
    // What the log already has is not named: nothing of it waits to be sent.
    assert_eq!(
        found.left_out,
        [
            held_back("edited.md", Why::Held),
            held_back("new.md", Why::NotRead)
        ]
    );
    assert_eq!(p.changes().len(), 3);
}

/// The index may have read an older text of it than the one that would be sent.
#[test]
fn a_text_a_filter_holds_is_not_sent_whatever_the_index_says() {
    let p = pass();
    synced(&p, FILE, "edited.md", "one\n", 3);
    p.write("edited.md", "one #no-ai\n");
    p.write("new.md", "---\ntags: [no-ai]\n---\nnew\n");
    let found = p.changed_as(|_| Judged::Clear);
    assert_eq!(found.changes, []);
    let held = ["edited.md", "new.md"].map(|path| held_back(path, Why::Held));
    assert_eq!(found.left_out, held);
}

#[test]
fn a_rename_the_index_has_not_read_is_no_delete_and_keeps_its_old_name() {
    let p = pass();
    synced(&p, FILE, "a.md", "one\n", 3);
    fs::rename(p.folder.join("a.md"), p.folder.join("b.md")).unwrap();
    p.write("A.md", "another\n");
    let judge = |path: &Path| match path.ends_with("b.md") {
        true => Judged::NotYet,
        false => Judged::Clear,
    };
    let found = p.changed_as(judge);
    let sent: Vec<_> = found
        .changes
        .iter()
        .map(|c| (c.path.as_str(), c.base))
        .collect();
    assert_eq!(sent, [("A (2).md", None)], "the log still has a.md");
    assert_eq!(found.left_out, [held_back("b.md", Why::NotRead)]);

    let found = p.changes();
    let moved: Vec<_> = found.iter().filter(|c| c.moved).collect();
    assert_eq!((moved[0].file, moved[0].path.as_str()), (FILE, "b.md"));
    assert_eq!(deletes(&found), 0);
}

/// The judge answers for the bytes that would be sent, whatever the file holds by then.
#[test]
fn a_text_is_cleared_by_its_own_bytes_and_no_later_ones() {
    let p = pass();
    p.write("a.md", "not read yet\n");
    let at = p.folder.join("a.md");
    let judge = |_: &Path, text: [u8; 32]| {
        fs::write(&at, "read\n").unwrap();
        match text == sha("read\n") {
            true => Judged::Clear,
            false => Judged::NotYet,
        }
    };
    let found = local_changes(&p.state, &p.vault, &p.folder, LOG, &p.here, &judge).unwrap();
    assert_eq!(found.changes, []);
    assert_eq!(found.left_out, [held_back("a.md", Why::NotRead)]);
}

#[test]
fn a_text_the_index_clears_by_its_hash_is_sent() {
    let p = pass();
    p.write("a.md", "one\n");
    let judge = |_: &Path, text: [u8; 32]| match text == sha("one\n") {
        true => Judged::Clear,
        false => Judged::NotYet,
    };
    let found = local_changes(&p.state, &p.vault, &p.folder, LOG, &p.here, &judge).unwrap();
    let sent: Vec<_> = found.changes.iter().map(|c| c.body.as_deref()).collect();
    assert_eq!(sent, [Some(&b"one\n"[..])]);
}
