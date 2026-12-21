//! `replace_unchanged_batch`: one result a file, and a refused file untouched.

use std::fs;
use std::path::Path;

use brain_platform::fs::{BatchWrite, Privacy, can_name, replace_unchanged_batch};

fn names(dir: &Path) -> Vec<String> {
    let mut found: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    found.sort();
    found
}

#[test]
fn a_batch_writes_every_file_it_accepts_and_leaves_a_refused_one() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("kept.md"), "mine").unwrap();
    fs::write(root.path().join("old.md"), "before").unwrap();
    let absent = |now: Option<&[u8]>| now.is_none();
    let before = |now: Option<&[u8]>| now == Some(b"before".as_slice());
    let writes = [
        BatchWrite {
            rel: Path::new("kept.md"),
            unchanged: &absent,
            bytes: b"theirs",
        },
        BatchWrite {
            rel: Path::new("old.md"),
            unchanged: &before,
            bytes: b"after",
        },
        BatchWrite {
            rel: Path::new("sub/deeper/new.md"),
            unchanged: &absent,
            bytes: b"new",
        },
        BatchWrite {
            rel: Path::new("../out.md"),
            unchanged: &absent,
            bytes: b"no",
        },
    ];
    let results = replace_unchanged_batch(root.path(), &writes, Privacy::Normal);
    let written: Vec<bool> = results.iter().map(Result::is_ok).collect();
    assert_eq!(written, [false, true, true, false], "{results:?}");
    let read = |p: &str| fs::read_to_string(root.path().join(p)).unwrap();
    assert_eq!(read("kept.md"), "mine");
    assert_eq!(read("old.md"), "after");
    assert_eq!(read("sub/deeper/new.md"), "new");
    assert_eq!(names(root.path()), ["kept.md", "old.md", "sub"]);
}

#[test]
fn a_refused_file_makes_no_folder() {
    let root = tempfile::tempdir().unwrap();
    let never = |_: Option<&[u8]>| false;
    let writes = [BatchWrite {
        rel: Path::new("sub/a.md"),
        unchanged: &never,
        bytes: b"a",
    }];
    assert!(replace_unchanged_batch(root.path(), &writes, Privacy::Normal)[0].is_err());
    assert!(names(root.path()).is_empty());
}

#[cfg(unix)]
#[test]
fn a_batch_keeps_a_notes_mode() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("locked.md");
    fs::write(&path, "before").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    let any = |_: Option<&[u8]>| true;
    let writes = [BatchWrite {
        rel: Path::new("locked.md"),
        unchanged: &any,
        bytes: b"after",
    }];
    replace_unchanged_batch(root.path(), &writes, Privacy::Normal)
        .remove(0)
        .unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o640
    );
}

#[test]
fn a_name_is_one_this_system_can_hold() {
    assert!(can_name("Plan (2).md"));
    assert!(!can_name(&"a".repeat(256)));
    assert!(can_name("Budget~2025.md"));
    assert!(can_name("Plan ~2 weeks.md"));
    for windows_only in [
        "a:b.md", "what?.md", "CON.md", "lpt1.md", "dot.", "space ", "PRIVAT~1",
    ] {
        assert_eq!(can_name(windows_only), !cfg!(windows), "{windows_only}");
    }
}
