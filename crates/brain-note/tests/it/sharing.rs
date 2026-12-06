use std::path::{Path, PathBuf};

use brain_note::sharing::{Sharing, named_private};
use brain_note::{Disclosure, Note, Place};

fn parsed(rel: &str, raw: &str) -> Note {
    let place = brain_note::Layout::default().place(Path::new(rel));
    Note::parse(Path::new(rel), raw, place)
}

fn sharing(shared: Option<&str>, save: &str) -> Sharing {
    Sharing {
        shared: shared.map(PathBuf::from),
        save: save.into(),
    }
}

#[test]
fn a_note_in_a_folder_named_private_at_any_depth_is_not_shared() {
    for rel in [
        "a/b/private/x.md",
        "a/inbox/x.md",
        "0-inbox/x.md",
        "Notes/PRIVATE/x.md",
    ] {
        assert_eq!(parsed(rel, "body").disclosure, Disclosure::Private, "{rel}");
    }
    for rel in ["a/b/x.md", "a/private.md"] {
        assert_eq!(parsed(rel, "body").disclosure, Disclosure::Shared, "{rel}");
    }
}

#[test]
fn the_name_of_the_file_itself_is_never_read_as_a_folder() {
    assert!(!named_private(Path::new("a/private")));
    assert!(named_private(Path::new("a/private/x")));
}

#[test]
fn folder_names_match_in_any_case() {
    for rel in ["a/Private/x.md", "a/INBOX/x.md", "a/0-Inbox/x.md"] {
        assert!(named_private(Path::new(rel)), "{rel}");
    }
}

#[test]
fn a_note_whose_visibility_is_private_unreadable_or_broken_is_not_shared() {
    let all = sharing(Some(""), "0-inbox");
    let effective = |raw: &str| {
        let n = parsed("x.md", raw);
        all.effective(Path::new("x.md"), n.disclosure)
    };
    for raw in [
        "---\nvisibility: private\n---\nb",
        "---\nvisibility: [shared]\n---\nb",
        "---\ntags: x\n visibility: shared\n---\nb",
        "---\nvisibility: shared\nb",
    ] {
        assert_eq!(effective(raw), Disclosure::Private, "{raw:?}");
    }
    assert_eq!(effective("b"), Disclosure::Shared);
}

#[test]
fn effective_is_private_outside_the_shared_folder_and_in_the_save_folder() {
    let some = sharing(Some("work"), "work/saved");
    let of = |s: &Sharing, rel: &str| s.effective(Path::new(rel), Disclosure::Shared);
    assert_eq!(of(&some, "work/a.md"), Disclosure::Shared);
    // The grant is the folder as it was chosen: where a disk holds both, `Work` was not.
    for rel in ["Work/a.md", "WORK/a.md"] {
        assert_eq!(of(&some, rel), Disclosure::Private, "{rel}");
    }
    assert_eq!(of(&some, "work/Saved/a.md"), Disclosure::Private);
    for rel in ["other/a.md", "work/saved/a.md", "works/a.md", "a.md"] {
        assert_eq!(of(&some, rel), Disclosure::Private, "{rel}");
    }
    assert_eq!(
        of(&sharing(None, "0-inbox"), "work/a.md"),
        Disclosure::Private
    );
    let whole = sharing(Some(""), "0-inbox");
    assert_eq!(of(&whole, "x.md"), Disclosure::Shared);
    assert_eq!(of(&whole, "0-inbox/a.md"), Disclosure::Private);
    let some = sharing(Some("work"), "0-inbox");
    assert_eq!(
        some.effective(Path::new("work/a.md"), Disclosure::Listed),
        Disclosure::Listed
    );
}

#[test]
fn a_note_that_says_nothing_is_silent() {
    for (rel, raw) in [
        ("x.md", "body"),
        ("x.md", "---\ntags: a\n---\nb"),
        ("a/private/x.md", "body"),
    ] {
        assert!(parsed(rel, raw).silent, "{rel} {raw:?}");
    }
    for (rel, raw) in [
        ("x.md", "---\nvisibility: shared\n---\nb"),
        ("x.md", "---\nvisibility: private\n---\nb"),
        ("x.md", "---\nvisibility: shared\nb"),
        ("0-inbox/x.md", "body"),
    ] {
        assert!(!parsed(rel, raw).silent, "{rel} {raw:?}");
    }
    assert_eq!(
        parsed("a/private/x.md", "b").disclosure,
        Disclosure::Private
    );
    assert!(!Note::parse(Path::new("x.md"), "b", Place::Inbox).silent);
}
