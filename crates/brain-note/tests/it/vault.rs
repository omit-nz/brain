use std::fs;
use std::path::Path;

use brain_note::{Entry, MAX_NOTE_BYTES, Place, Skip, Vault, rel_key};

/// macOS and Windows disks ignore case, so `Private/` is the private folder there; folding case
/// everywhere errs towards private on a disk that does not.
#[test]
fn a_layout_folder_in_another_case_keeps_its_place() {
    let root = tempfile::tempdir().unwrap();
    put(root.path(), "Private/salary.md", "pay\n");
    put(root.path(), "0-Inbox/draft.md", "draft\n");
    put(root.path(), "PRIVATE-notes/open.md", "open\n");
    let vault = Vault::open(root.path()).unwrap();
    let mut places: Vec<(String, Place)> = vault
        .walk()
        .filter_map(|e| match e {
            Entry::Note { rel, place } => Some((rel_key(&rel), place)),
            Entry::Skipped { .. } => None,
        })
        .collect();
    places.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        places,
        vec![
            ("0-Inbox/draft.md".to_string(), Place::Inbox),
            ("PRIVATE-notes/open.md".to_string(), Place::Kept),
            ("Private/salary.md".to_string(), Place::Private),
        ]
    );
}

/// A file the walk would not yield is not one a guard may read either.
#[test]
fn walks_agrees_with_the_walk() {
    let root = tempfile::tempdir().unwrap();
    let rels = [
        "a.md",
        "n/b.md",
        ".x/a.md",
        "_x/a.md",
        "_archive/a.md",
        ".a.md",
        "a.txt",
        "x/_a.md",
        "_a.md",
    ];
    for rel in rels {
        put(root.path(), rel, "x\n");
    }
    let vault = Vault::open(root.path()).unwrap();
    let walked: Vec<String> = notes(&vault).into_iter().map(|(rel, _)| rel).collect();
    for rel in rels {
        assert_eq!(
            vault.walks(Path::new(rel)),
            walked.iter().any(|w| w == rel),
            "{rel}"
        );
    }
    assert!(vault.walks(Path::new("a.md")) && !vault.walks(Path::new("_x/a.md")));
}

fn put(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

fn link_dir(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        let ok = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .status()
            .unwrap()
            .success();
        assert!(ok, "mklink /J failed");
    }
}

fn notes(v: &Vault) -> Vec<(String, Place)> {
    v.walk()
        .filter_map(|e| match e {
            Entry::Note { rel, place } => Some((rel_key(&rel), place)),
            Entry::Skipped { .. } => None,
        })
        .collect()
}

fn skipped(v: &Vault) -> Vec<(String, Skip)> {
    v.walk()
        .filter_map(|e| match e {
            Entry::Skipped { rel, why } => Some((rel_key(&rel), why)),
            Entry::Note { .. } => None,
        })
        .collect()
}

fn keys(v: &Vault) -> Vec<String> {
    notes(v).into_iter().map(|(k, _)| k).collect()
}

#[test]
fn the_walk_takes_md_files_only() {
    let d = tempfile::tempdir().unwrap();
    for f in ["a.md", "b.txt", "c.MD", "d.markdown", "e/f.md", "g"] {
        put(d.path(), f, "x");
    }
    let v = Vault::open(d.path()).unwrap();
    assert_eq!(keys(&v), vec!["a.md", "e/f.md"]);
}

#[test]
fn dot_and_underscore_folders_are_not_walked() {
    let d = tempfile::tempdir().unwrap();
    for f in [
        ".obsidian/w.md",
        "_archive/a.md",
        "_system/s.md",
        ".hidden.md",
        "kept/.trash/x.md",
        "ok.md",
    ] {
        put(d.path(), f, "x");
    }
    let v = Vault::open(d.path()).unwrap();
    assert_eq!(keys(&v), vec!["ok.md"]);
    assert_eq!(skipped(&v), vec![]);
}

#[test]
fn the_walk_never_follows_a_link() {
    let d = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    put(outside.path(), "theirs.md", "x");
    put(d.path(), "mine.md", "x");
    link_dir(outside.path(), &d.path().join("linked"));
    link_dir(outside.path(), &d.path().join("looks.md"));
    let v = Vault::open(d.path()).unwrap();
    assert_eq!(keys(&v), vec!["mine.md"]);
    assert_eq!(
        skipped(&v),
        vec![
            ("linked".into(), Skip::Link),
            ("looks.md".into(), Skip::Link)
        ]
    );
    assert_eq!(v.read(Path::new("looks.md")), Err(Skip::Link));
    assert_eq!(v.read(Path::new("linked/theirs.md")), Err(Skip::Link));
}

#[test]
fn a_root_that_is_a_link_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    link_dir(outside.path(), &d.path().join("vault"));
    assert!(Vault::open(&d.path().join("vault")).is_err());
    assert!(Vault::open(&d.path().join("missing")).is_err());
}

#[test]
fn oversize_and_binary_files_are_skipped_with_a_reason() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "big.md", &"x".repeat(MAX_NOTE_BYTES as usize + 1));
    put(d.path(), "edge.md", &"y".repeat(MAX_NOTE_BYTES as usize));
    fs::write(d.path().join("bin.md"), [0xff, 0xfe, 0x00, 0x80]).unwrap();
    let v = Vault::open(d.path()).unwrap();
    assert_eq!(keys(&v), vec!["bin.md", "edge.md"]);
    assert_eq!(
        skipped(&v),
        vec![("big.md".into(), Skip::TooLarge(MAX_NOTE_BYTES + 1))]
    );
    assert_eq!(v.read(Path::new("bin.md")), Err(Skip::NotUtf8));
    assert_eq!(
        v.read(Path::new("big.md")),
        Err(Skip::TooLarge(MAX_NOTE_BYTES + 1))
    );
    assert_eq!(
        v.read(Path::new("edge.md")).unwrap().len(),
        MAX_NOTE_BYTES as usize
    );
}

/// Holds a folder so the walk cannot list it: mode 000 on Unix, an open handle that shares
/// nothing on Windows.
struct Locked {
    #[cfg(unix)]
    path: std::path::PathBuf,
    #[cfg(windows)]
    _handle: fs::File,
}

impl Locked {
    fn new(path: &Path) -> Locked {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
            Locked {
                path: path.to_path_buf(),
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
            let handle = fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
                .open(path)
                .unwrap();
            Locked { _handle: handle }
        }
    }
}

#[cfg(unix)]
impl Drop for Locked {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&self.path, fs::Permissions::from_mode(0o755));
    }
}

#[test]
fn an_unreadable_folder_is_skipped_and_the_walk_goes_on() {
    let d = tempfile::tempdir().unwrap();
    for f in ["a.md", "locked/x.md", "z/b.md"] {
        put(d.path(), f, "x");
    }
    let v = Vault::open(d.path()).unwrap();
    let _lock = Locked::new(&d.path().join("locked"));
    assert_eq!(keys(&v), vec!["a.md", "z/b.md"]);
    let s = skipped(&v);
    assert_eq!(s.len(), 1, "{s:?}");
    assert_eq!(s[0].0, "locked");
    assert!(matches!(s[0].1, Skip::Unreadable(_)), "{s:?}");
}

#[test]
fn a_folder_named_x_md_is_walked_into() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "x.md/inner.md", "x");
    let v = Vault::open(d.path()).unwrap();
    assert_eq!(keys(&v), vec!["x.md/inner.md"]);
}

#[test]
fn places_follow_the_layout() {
    let d = tempfile::tempdir().unwrap();
    for f in [
        "0-inbox/i.md",
        "private/p.md",
        "working-memory/w.md",
        "3-permanent/k.md",
        "inbox.md",
    ] {
        put(d.path(), f, "x");
    }
    let v = Vault::open(d.path()).unwrap();
    assert_eq!(
        notes(&v),
        vec![
            ("0-inbox/i.md".into(), Place::Inbox),
            ("3-permanent/k.md".into(), Place::Kept),
            ("inbox.md".into(), Place::Kept),
            ("private/p.md".into(), Place::Private),
            ("working-memory/w.md".into(), Place::Kept),
        ]
    );
}

#[test]
fn the_walk_order_is_stable() {
    let d = tempfile::tempdir().unwrap();
    for f in ["b.md", "a/z.md", "C.md", "a.md", "c/a.md"] {
        put(d.path(), f, "x");
    }
    let v = Vault::open(d.path()).unwrap();
    let first = keys(&v);
    assert_eq!(first, vec!["C.md", "a/z.md", "a.md", "b.md", "c/a.md"]);
    assert_eq!(keys(&v), first);
}

/// What the folder match said before floors, spelled out: ASCII case folds, nothing else does.
#[test]
fn with_floors_off_the_folder_match_is_the_one_it_always_was() {
    let under = |rel, folder| brain_note::under_with(false, Path::new(rel), Path::new(folder));
    assert!(under("Clients/acme.md", "clients"));
    assert!(!under("clients-old/acme.md", "clients"));
    // A `..` path is read as spelled, not failed closed.
    assert!(!under("a/../clients/acme.md", "clients"));
    // An accented name in decomposed form is another name, and so is its capital.
    assert!(!under("cafe\u{301}/menu.md", "caf\u{e9}"));
    assert!(!under("\u{c9}tat/menu.md", "\u{e9}tat"));
}

#[test]
fn with_floors_on_the_folder_match_folds_what_the_normaliser_folds() {
    let under = |rel, folder| brain_note::under_with(true, Path::new(rel), Path::new(folder));
    assert!(under("Clients/acme.md", "clients"));
    assert!(!under("clients-old/acme.md", "clients"));
    assert!(under("a/../clients/acme.md", "clients"));
    assert!(under("cafe\u{301}/menu.md", "caf\u{e9}"));
    assert!(under("\u{c9}tat/menu.md", "\u{e9}tat"));
}

#[test]
fn the_folder_match_follows_the_gate() {
    // Whatever the gate says, a note under its folder is under it.
    assert!(brain_note::under(
        Path::new("clients/acme.md"),
        Path::new("clients")
    ));
    let spelled = Path::new("a/../clients/acme.md");
    assert_eq!(
        brain_note::under(spelled, Path::new("clients")),
        brain_note::floor::floors_enabled()
    );
}

/// What a pass never searches by its text: a memory copy holding a secret or standing in for one,
/// and a room post written again. A note of the person's that holds a secret is searched.
#[test]
fn only_a_memory_copy_is_left_unsearched_for_what_it_holds() {
    let root = tempfile::tempdir().unwrap();
    let vault = Vault::open(root.path()).unwrap();
    let keyed = format!("password: {}\n", "q7".repeat(6));
    let stand_in = "---\nwithheld: credential\n---\nnot copied\n";
    let copy = "---\ncopy_of: 01920000-0000-7000-8000-000000000009\n---\nsaid\n";
    for (path, raw, why) in [
        ("working-memory/-p/key.md", &*keyed, Some(Skip::Credential)),
        ("working-memory/-p/out.md", stand_in, Some(Skip::Credential)),
        ("working-memory/-p/plain.md", "a memory\n", None),
        ("key.md", &*keyed, None),
        ("out.md", stand_in, None),
        ("rooms/desk/copy.md", copy, Some(Skip::RoomCopy)),
        ("rooms/desk/post.md", "said\n", None),
    ] {
        assert_eq!(vault.never_searched(Path::new(path), raw), why, "{path}");
    }
}
