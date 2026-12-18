//! `brain memory add`: a memory and its index line are written together, and nothing is written
//! for one that is wrong.

use std::fs;
use std::path::{Path, PathBuf};

use super::Home;

/// A set up home: a refusal in these tests is never "brain is not set up".
fn home() -> Home {
    let h = Home::new();
    h.init();
    h
}

/// A project's memory folder, with an index.
struct Folder {
    root: tempfile::TempDir,
}

impl Folder {
    fn new(index: &str) -> Folder {
        let root = tempfile::tempdir().unwrap();
        let folder = Folder { root };
        fs::create_dir_all(folder.dir()).unwrap();
        fs::write(folder.index(), index).unwrap();
        folder
    }

    fn dir(&self) -> PathBuf {
        self.root.path().join("projects/-kiln/memory")
    }

    fn index(&self) -> PathBuf {
        self.dir().join("MEMORY.md")
    }

    /// Every file in the memory folder, with its words.
    fn files(&self) -> Vec<(String, String)> {
        let mut out: Vec<_> = fs::read_dir(self.dir())
            .unwrap()
            .map(|e| {
                let p = e.unwrap().path();
                let name = p.file_name().unwrap().to_string_lossy().into_owned();
                (name, fs::read_to_string(&p).unwrap())
            })
            .collect();
        out.sort();
        out
    }
}

/// `brain memory add` with `body` on standard input: whether it worked, what it said, and what
/// it complained of.
fn add(
    h: &Home,
    index: &Path,
    name: &str,
    description: &str,
    body: &str,
) -> (bool, String, String) {
    let out = h
        .brain()
        .args(["memory", "add", "--type", "feedback", "--name", name])
        .args(["--description", description, "--index"])
        .arg(index)
        .write_stdin(body)
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// A refusal that left the folder as it was.
fn refused(
    h: &Home,
    folder: &Folder,
    index: &Path,
    name: &str,
    description: &str,
    body: &str,
) -> String {
    let before = folder.files();
    let (ok, _, why) = add(h, index, name, description, body);
    assert!(!ok, "brain wrote {name} where it should refuse");
    assert_eq!(folder.files(), before, "a refusal wrote something: {why}");
    why
}

#[test]
fn a_memory_and_its_line_are_written_together() {
    let h = home();
    let folder = Folder::new("- [older](older.md) : an older one");
    let (ok, said, why) = add(
        &h,
        &folder.index(),
        "tabs-over-spaces",
        "the person wants tabs",
        "Use tabs.\n",
    );
    assert!(ok, "{why}");
    assert!(said.contains("tabs-over-spaces.md"), "{said}");
    let files = folder.files();
    let memory = &files
        .iter()
        .find(|(n, _)| n == "tabs-over-spaces.md")
        .unwrap()
        .1;
    assert!(memory.starts_with(
        "---\nname: tabs-over-spaces\ndescription: the person wants tabs\nmetadata:\n  type: feedback\n  modified: "
    ));
    assert!(memory.ends_with("---\n\nUse tabs.\n"), "{memory}");
    // The index had no final newline: the new line starts on its own.
    assert_eq!(
        fs::read_to_string(folder.index()).unwrap(),
        "- [older](older.md) : an older one\n- [tabs-over-spaces](tabs-over-spaces.md) : the person wants tabs\n"
    );
}

#[test]
fn an_index_outside_a_memory_folder_is_refused() {
    let h = home();
    let folder = Folder::new("- [a](a.md) : a\n");
    let elsewhere = folder.root.path().join("notes");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::write(elsewhere.join("MEMORY.md"), "- [a](a.md) : a\n").unwrap();
    let why = refused(&h, &folder, &elsewhere.join("MEMORY.md"), "x", "x", "x");
    assert!(why.contains("not an index"), "{why}");
    assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 1);
}

#[test]
fn an_index_that_is_not_a_markdown_file_or_not_there_is_refused() {
    let h = home();
    let folder = Folder::new("- [a](a.md) : a\n");
    fs::write(folder.dir().join("notes.txt"), "").unwrap();
    let why = refused(&h, &folder, &folder.dir().join("notes.txt"), "x", "x", "x");
    assert!(why.contains("not an index"), "{why}");
    let why = refused(&h, &folder, &folder.dir().join("OTHER.md"), "x", "x", "x");
    assert!(why.contains("no such index"), "{why}");
}

#[cfg(unix)]
#[test]
fn an_index_that_is_a_link_is_refused() {
    let h = home();
    let folder = Folder::new("- [a](a.md) : a\n");
    let real = folder.root.path().join("real.md");
    fs::write(&real, "- [a](a.md) : a\n").unwrap();
    std::os::unix::fs::symlink(&real, folder.dir().join("LINKED.md")).unwrap();
    let before = fs::read_to_string(&real).unwrap();
    let why = refused(&h, &folder, &folder.dir().join("LINKED.md"), "x", "x", "x");
    assert!(why.contains("a link"), "{why}");
    assert_eq!(fs::read_to_string(&real).unwrap(), before);
}

#[test]
fn a_name_that_is_not_a_file_name_is_refused() {
    let h = home();
    let folder = Folder::new("- [a](a.md) : a\n");
    for name in [
        "../x",
        "a/b",
        "",
        "_brain_x",
        "Memory",
        "two words",
        ".hidden",
    ] {
        let why = refused(&h, &folder, &folder.index(), name, "x", "x");
        assert!(why.contains("not a file name"), "{name}: {why}");
    }
}

#[test]
fn a_description_of_two_lines_or_none_and_no_words_are_refused() {
    let h = home();
    let folder = Folder::new("- [a](a.md) : a\n");
    assert!(refused(&h, &folder, &folder.index(), "x", "one\ntwo", "x").contains("one line"));
    assert!(refused(&h, &folder, &folder.index(), "x", "  ", "x").contains("one line"));
    assert!(refused(&h, &folder, &folder.index(), "x", "x", " \n").contains("standard input"));
}

#[test]
fn a_memory_that_a_file_there_covers_is_refused() {
    let h = home();
    let folder = Folder::new("- [tabs](tabs.md) : tabs\n- [spaces](spaces.md) : spaces\n");
    fs::write(
        folder.dir().join("tabs.md"),
        "---\nname: tabs\ndescription: The Person wants tabs.\nmetadata:\n  type: feedback\n---\nTabs.\n",
    )
    .unwrap();
    // The same name.
    let why = refused(&h, &folder, &folder.index(), "tabs", "something else", "x");
    assert!(why.contains("tabs.md"), "{why}");
    // The same description, in other words' case and marks.
    let why = refused(
        &h,
        &folder,
        &folder.index(),
        "indent",
        "the person wants tabs",
        "x",
    );
    assert!(why.contains("tabs.md"), "{why}");
    // A line already pointing at the file, though the file is gone.
    let why = refused(&h, &folder, &folder.index(), "spaces", "other", "x");
    assert!(why.contains("pointing at spaces.md"), "{why}");
}

#[test]
fn a_memory_that_holds_a_key_is_refused() {
    let h = home();
    let folder = Folder::new("- [a](a.md) : a\n");
    // Built here so that no secret-shaped text sits in the file.
    let body = format!("password: {}\n", ["hunter", "2hunter", "2"].concat());
    let why = refused(
        &h,
        &folder,
        &folder.index(),
        "login",
        "how to log in",
        &body,
    );
    assert!(why.contains("key or password"), "{why}");
}

fn long_index(n: usize) -> String {
    (0..n)
        .map(|i| format!("- [feedback_{i:03}](feedback_{i:03}.md): rule {i}\n"))
        .collect()
}

fn followed_with_long_index(folder: &Folder, h: &Home) {
    let dir = folder.dir();
    for i in 0..200 {
        let name = format!("feedback_{i:03}");
        let memory = format!(
            "---\nname: {name}\nmetadata:\n  type: feedback\n  modified: 2026-{:02}-{:02}T10:00:00Z\n---\nrule {i}\n",
            1 + i / 28,
            1 + i % 28
        );
        fs::write(dir.join(format!("{name}.md")), memory).unwrap();
    }
    fs::write(folder.index(), long_index(200)).unwrap();
    h.init();
    h.run(&[
        "memory",
        "follow",
        folder.root.path().join("projects").to_str().unwrap(),
    ]);
}

#[test]
fn an_add_trims_where_the_person_said_yes_and_not_before() {
    let h = home();
    let folder = Folder::new("");
    followed_with_long_index(&folder, &h);
    let long = fs::read_to_string(folder.index()).unwrap();
    let (ok, said, why) = add(&h, &folder.index(), "first", "no yes was given", "x");
    assert!(ok, "{why}");
    assert!(!said.contains("memory trim"), "{said}");
    assert!(
        fs::read_to_string(folder.index())
            .unwrap()
            .starts_with(&long)
    );

    h.run(&["memory", "trim", "on"]);
    // A session writes the long index back; the add is what trims it.
    fs::write(folder.index(), &long).unwrap();
    let (ok, said, why) = add(&h, &folder.index(), "second", "after the yes", "x");
    assert!(ok, "{why}");
    assert!(said.contains("memory trim"), "{said}");
    let index = fs::read_to_string(folder.index()).unwrap();
    assert!(
        index.lines().count() < 155,
        "{} lines",
        index.lines().count()
    );
    // The new line is the newest, so it stays.
    assert!(index.contains("(second.md)"), "{index}");
}
