//! `remove_unchanged`: the one delete of a note, only of the bytes sync wrote, never through a link.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use brain_platform::fs::remove_unchanged;

fn holds(bytes: &'static [u8]) -> impl Fn(&[u8]) -> bool {
    move |now| now == bytes
}

#[test]
fn a_file_that_still_holds_what_sync_wrote_is_removed() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("sub")).unwrap();
    fs::write(root.path().join("sub/a.md"), "theirs").unwrap();
    remove_unchanged(root.path(), Path::new("sub/a.md"), &holds(b"theirs")).unwrap();
    assert!(!root.path().join("sub/a.md").exists());
    // The folder it was in stays.
    assert!(root.path().join("sub").is_dir());
}

#[test]
fn a_changed_or_missing_file_is_left() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("a.md"), "edited here").unwrap();
    let changed = remove_unchanged(root.path(), Path::new("a.md"), &holds(b"theirs"));
    assert!(changed.is_err());
    assert_eq!(fs::read(root.path().join("a.md")).unwrap(), b"edited here");
    let missing = remove_unchanged(root.path(), Path::new("b.md"), &holds(b"theirs"));
    assert_eq!(missing.unwrap_err().kind(), ErrorKind::NotFound);
}

#[test]
fn a_path_that_leaves_its_root_is_refused() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("a.md"), "theirs").unwrap();
    let rel = Path::new("..")
        .join(outside.path().file_name().unwrap())
        .join("a.md");
    assert!(remove_unchanged(root.path(), &rel, &holds(b"theirs")).is_err());
    assert!(
        remove_unchanged(root.path(), &outside.path().join("a.md"), &holds(b"theirs")).is_err()
    );
    assert!(outside.path().join("a.md").exists());
}

#[cfg(unix)]
#[test]
fn a_link_anywhere_on_the_path_deletes_nothing() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("a.md"), "theirs").unwrap();
    // A folder swapped for a link to somewhere else.
    std::os::unix::fs::symlink(outside.path(), root.path().join("sub")).unwrap();
    assert!(remove_unchanged(root.path(), Path::new("sub/a.md"), &holds(b"theirs")).is_err());
    // A note swapped for a link to a file elsewhere with the same bytes.
    std::os::unix::fs::symlink(outside.path().join("a.md"), root.path().join("b.md")).unwrap();
    assert!(remove_unchanged(root.path(), Path::new("b.md"), &holds(b"theirs")).is_err());
    assert!(outside.path().join("a.md").exists());
    assert!(root.path().join("b.md").symlink_metadata().is_ok());
}
