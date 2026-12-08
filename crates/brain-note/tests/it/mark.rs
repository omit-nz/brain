use std::fs;
use std::path::Path;

use brain_note::mark::{Mark, MarkError, read, write};
use brain_note::{Entry, Vault};
use uuid::Uuid;

const ID: &str = "0193b000-0000-7000-8000-0000000000ff";

fn with(text: &[u8]) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join(".brain"), text).unwrap();
    root
}

#[test]
fn a_mark_round_trips() {
    let root = tempfile::tempdir().unwrap();
    for made in [true, false] {
        let mark = Mark {
            id: ID.parse().unwrap(),
            made,
        };
        write(root.path(), &mark).unwrap();
        assert_eq!(read(root.path()).unwrap(), Some(mark));
    }
}

#[test]
fn a_missing_mark_is_none() {
    let root = tempfile::tempdir().unwrap();
    assert_eq!(read(root.path()).unwrap(), None);
}

#[test]
fn a_mark_with_two_ids_is_a_conflict() {
    let other = Uuid::nil();
    for text in [
        format!("id = \"{ID}\"\nid = \"{other}\"\nmade = true\n"),
        format!("id = \"{ID}\"\nmade = true\nmade = false\n"),
        format!("<<<<<<< ours\nid = \"{ID}\"\n=======\nid = \"{other}\"\n>>>>>>> theirs\n"),
    ] {
        let root = with(text.as_bytes());
        assert!(
            matches!(read(root.path()), Err(MarkError::Conflict)),
            "{text}"
        );
    }
}

#[test]
fn an_unreadable_mark_is_not_an_absent_one() {
    for text in [
        b"\xff\xfe".to_vec(),
        b"id = \"not a uuid\"\nmade = true\n".to_vec(),
        format!("id = \"{ID}\"\nmade = true\nname = \"x\"\n").into_bytes(),
        format!("id = \"{ID}\"\n").into_bytes(),
        b"made = true\n".to_vec(),
        format!("id: {ID}\n").into_bytes(),
    ] {
        let root = with(&text);
        assert!(
            matches!(read(root.path()), Err(MarkError::Unreadable(_))),
            "{:?}",
            String::from_utf8_lossy(&text)
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let elsewhere = with(format!("id = \"{ID}\"\nmade = true\n").as_bytes());
        std::os::unix::fs::symlink(elsewhere.path().join(".brain"), root.path().join(".brain"))
            .unwrap();
        assert!(matches!(read(root.path()), Err(MarkError::Unreadable(_))));
        let locked = with(format!("id = \"{ID}\"\nmade = true\n").as_bytes());
        let file = locked.path().join(".brain");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::read(&file).is_ok() {
            println!("skipped: this user reads a mode 0 file");
        } else {
            assert!(matches!(read(locked.path()), Err(MarkError::Unreadable(_))));
        }
    }
}

#[test]
fn the_walk_skips_the_vault_mark() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join(".brain")).unwrap();
    fs::write(root.path().join(".brain/x.md"), "x").unwrap();
    fs::write(root.path().join("y.md"), "y").unwrap();
    let vault = Vault::open(root.path()).unwrap();
    let notes: Vec<_> = vault
        .walk()
        .filter_map(|e| match e {
            Entry::Note { rel, .. } => Some(rel),
            Entry::Skipped { .. } => None,
        })
        .collect();
    assert_eq!(notes, [Path::new("y.md")]);
    assert!(!vault.walks(Path::new(".brain/x.md")));
}
