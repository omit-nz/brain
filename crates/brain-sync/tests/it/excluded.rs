//! The one rule of what is never synced, and the paths taken from a teammate.

use std::fs;
use std::path::{Path, PathBuf};

use brain_note::Vault;
use brain_sync::folder::{Excluded, excluded, safe_path};

const SAVE: &str = "work/saved";

fn vault() -> (tempfile::TempDir, Vault) {
    let dir = tempfile::tempdir().unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    (dir, vault)
}

fn judge(vault: &Vault, rel: &str, body: &[u8]) -> Option<Excluded> {
    excluded(vault, Path::new(SAVE), Path::new(rel), body)
}

/// A key shape built at run time, so none is in the repository.
fn secret() -> String {
    format!("aws key {}{}", "AKIA", "Q".repeat(16))
}

#[test]
fn a_plain_note_is_not_excluded() {
    let (_dir, vault) = vault();
    for rel in ["work/a.md", "work/deep/er/b.md", "work/inboxes/c.md"] {
        assert_eq!(judge(&vault, rel, b"# A\n"), None, "{rel}");
    }
    let shared = b"---\nvisibility: shared\n---\ntext\n";
    assert_eq!(judge(&vault, "work/a.md", shared), None);
}

#[test]
fn each_excluded_case_is_named() {
    let (_dir, vault) = vault();
    let cases = [
        ("work/.hidden.md", Excluded::Hidden),
        ("work/.brain-floor.toml", Excluded::Hidden),
        (".git/x.md", Excluded::Hidden),
        ("work/.cache/x.md", Excluded::Hidden),
        ("work/_drafts/x.md", Excluded::Underscore),
        ("work/_brain_notes.md", Excluded::Underscore),
        ("_archive/work/x.md", Excluded::Archive),
        ("_Archive/x.md", Excluded::Archive),
        ("working-memory/x.md", Excluded::Memory),
        ("Working-Memory/x.md", Excluded::Memory),
        ("work/saved/x.md", Excluded::SaveFolder),
        ("Work/Saved/deep/x.md", Excluded::SaveFolder),
        ("0-inbox/x.md", Excluded::Inbox),
        ("work/inbox/x.md", Excluded::Inbox),
        ("private/x.md", Excluded::Private),
        ("work/a/Private/b/x.md", Excluded::Private),
        ("../x.md", Excluded::Outside),
        ("work/../x.md", Excluded::Outside),
        ("/etc/x.md", Excluded::Outside),
        ("", Excluded::Outside),
        ("work/x.txt", Excluded::Outside),
    ];
    for (rel, why) in cases {
        assert_eq!(judge(&vault, rel, b"text\n"), Some(why), "{rel}");
    }
}

/// A disk takes another case of a letter, and its decomposed form, for the same folder.
#[test]
fn the_save_folder_is_matched_as_a_disk_spells_it() {
    let (_dir, vault) = vault();
    let save = Path::new("work/\u{e9}t\u{e9}");
    for rel in [
        "work/\u{c9}T\u{c9}/x.md",
        "work/e\u{301}te\u{301}/x.md",
        "Work/E\u{301}TE\u{301}/deep/x.md",
    ] {
        let got = excluded(&vault, save, Path::new(rel), b"text\n");
        assert_eq!(got, Some(Excluded::SaveFolder), "{rel}");
    }
    let beside = excluded(&vault, save, Path::new("work/ete/x.md"), b"text\n");
    assert_eq!(beside, None);
}

#[test]
fn what_a_note_says_and_holds_excludes_it() {
    let (_dir, vault) = vault();
    let private = b"---\nvisibility: private\n---\ntext\n";
    let listed = b"---\nvisibility: listed\n---\ntext\n";
    let broken = b"---\nvisibility: [\n---\ntext\n";
    for body in [&private[..], listed, broken, b"\xff\xfe not text"] {
        assert_eq!(
            judge(&vault, "work/x.md", body),
            Some(Excluded::VisibilityPrivate),
            "{body:?}"
        );
    }
    assert_eq!(
        judge(&vault, "work/x.md", secret().as_bytes()),
        Some(Excluded::HoldsSecret)
    );
    let most = vec![b'a'; 1 << 20];
    assert_eq!(judge(&vault, "work/x.md", &most), None);
    let over = vec![b'a'; (1 << 20) + 1];
    assert_eq!(judge(&vault, "work/x.md", &over), Some(Excluded::TooLarge));
}

#[cfg(unix)]
#[test]
fn a_link_on_the_way_or_at_the_file_excludes_it() {
    let (dir, vault) = vault();
    let elsewhere = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("work")).unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), dir.path().join("work/linked")).unwrap();
    std::os::unix::fs::symlink(elsewhere.path().join("a"), dir.path().join("work/a.md")).unwrap();
    assert_eq!(
        judge(&vault, "work/linked/x.md", b"x"),
        Some(Excluded::Link)
    );
    assert_eq!(judge(&vault, "work/a.md", b"x"), Some(Excluded::Link));
}

/// Whatever the walk leaves out is refused, or the next pass would read it as deleted.
#[test]
fn nothing_the_walk_skips_is_let_through() {
    let (dir, vault) = vault();
    let paths = [
        "a.md",
        ".b.md",
        ".c/d.md",
        "_e/f.md",
        "_archive/g.md",
        "h/_i/j.md",
        "k/l.md",
        "m.MD",
    ];
    for rel in paths {
        let at = dir.path().join(rel);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(at, "text").unwrap();
        if judge(&vault, rel, b"text").is_none() {
            assert!(vault.walks(Path::new(rel)), "{rel} is let through");
        }
    }
}

#[test]
fn a_path_from_a_teammate_is_relative_plain_markdown() {
    for good in ["a.md", "a/b c/d.md", "Note (conflict, x, 2026).md", "é.md"] {
        assert_eq!(safe_path(good).unwrap(), PathBuf::from(good), "{good}");
    }
    let bad = [
        "",
        "a",
        "a.txt",
        ".md",
        "/a.md",
        "../a.md",
        "a/../b.md",
        "a/./b.md",
        "./a.md",
        "a//b.md",
        "a/",
        "a\\b.md",
        "a\u{0}.md",
        "a\nb.md",
        "a\u{7f}.md",
        "C:/a.md",
        "C:a.md",
    ];
    for path in bad {
        assert!(safe_path(path).is_err(), "{path:?}");
    }
}
