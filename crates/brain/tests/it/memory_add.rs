//! `brain memory add`: a memory and its index line are written together, and nothing is written
//! for one that is wrong.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

use brain_index::sessions::project_name;
use brain_platform::clock::{Clock, SystemClock};
use brain_platform::fs::Lock;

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

    /// A folder routed by indexes, as a person keeps them: one first line says what each is for.
    fn routed() -> Folder {
        let folder = Folder::new("- [older](older.md): an older one\n");
        for (file, first) in [
            ("_index_feedback_design.md", "# Rules for UI and mockups"),
            ("_index_feedback_content.md", "# Rules for posts and decks"),
            ("_index_reference.md", "# Tool and CI gotchas"),
        ] {
            fs::write(folder.dir().join(file), format!("{first}\n")).unwrap();
        }
        folder
    }

    fn read(&self, file: &str) -> String {
        fs::read_to_string(self.dir().join(file)).unwrap()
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

/// `brain memory add` of a feedback memory called `name` with `body` on standard input and
/// `extra` arguments: whether it worked, what it said, and what it complained of.
fn run(
    h: &Home,
    folder: &Folder,
    name: &str,
    description: &str,
    body: &str,
    extra: &[&str],
) -> (bool, String, String) {
    run_as(h, folder, "feedback", name, description, body, extra)
}

fn run_as(
    h: &Home,
    folder: &Folder,
    kind: &str,
    name: &str,
    description: &str,
    body: &str,
    extra: &[&str],
) -> (bool, String, String) {
    let out = h
        .brain()
        .args(["memory", "add", "--type", kind, "--name", name])
        .args([
            "--title",
            "A title",
            "--description",
            description,
            "--folder",
        ])
        .arg(folder.dir())
        .args(extra)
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
    name: &str,
    description: &str,
    body: &str,
    extra: &[&str],
) -> String {
    let before = folder.files();
    let (ok, _, why) = run(h, folder, name, description, body, extra);
    assert!(!ok, "brain wrote {name} where it should refuse");
    assert_eq!(folder.files(), before, "a refusal wrote something: {why}");
    why
}

#[test]
fn a_memory_is_written_and_its_line_goes_to_the_index_its_type_and_topic_route_to() {
    let h = home();
    let folder = Folder::routed();
    let (ok, said, why) = run(
        &h,
        &folder,
        "tabs-over-spaces",
        "the person wants tabs",
        "Use tabs.\n",
        &["--topic", "design"],
    );
    assert!(ok, "{why}");
    assert!(said.contains("_index_feedback_design.md"), "{said}");
    let memory = folder.read("tabs-over-spaces.md");
    assert!(memory.starts_with(
        "---\nname: \"tabs-over-spaces\"\ndescription: \"the person wants tabs\"\nmetadata:\n  type: feedback\n  modified: "
    ));
    assert!(memory.ends_with("---\n\nUse tabs.\n"), "{memory}");
    let line = folder.read("_index_feedback_design.md");
    let line = line.lines().last().unwrap();
    assert!(
        line.starts_with("- [A title](tabs-over-spaces.md): the person wants tabs (20"),
        "{line}"
    );
    assert!(line.ends_with(')'), "{line}");
    // Nothing else was touched: not MEMORY.md, not the other indexes.
    assert_eq!(
        folder.read("MEMORY.md"),
        "- [older](older.md): an older one\n"
    );
    assert_eq!(
        folder.read("_index_feedback_content.md"),
        "# Rules for posts and decks\n"
    );
}

#[test]
fn a_type_with_one_index_needs_no_topic_and_the_first_line_names_a_topic() {
    let h = home();
    let folder = Folder::routed();
    let (ok, said, why) = run_as(&h, &folder, "reference", "ci-gotcha", "a gotcha", "x", &[]);
    assert!(ok, "{why}");
    assert!(said.contains("_index_reference.md"), "{said}");
    // `posts` is in the first line of the content index, not in its name.
    let (ok, said, why) = run(
        &h,
        &folder,
        "voice",
        "the voice",
        "x",
        &["--topic", "posts"],
    );
    assert!(ok, "{why}");
    assert!(said.contains("_index_feedback_content.md"), "{said}");
}

#[test]
fn a_type_with_several_indexes_and_no_topic_is_an_error_that_names_them() {
    let h = home();
    let folder = Folder::routed();
    let why = refused(&h, &folder, "x", "x", "x", &[]);
    assert!(why.contains("more than one feedback index"), "{why}");
    assert!(why.contains("_index_feedback_design.md"), "{why}");
    assert!(why.contains("_index_feedback_content.md"), "{why}");
    assert!(!why.contains("_index_reference.md"), "{why}");
}

#[test]
fn a_topic_that_fits_none_or_a_type_with_no_index_is_an_error_that_names_the_choices() {
    let h = home();
    let folder = Folder::routed();
    let why = refused(&h, &folder, "x", "x", "x", &["--topic", "plumbing"]);
    assert!(why.contains("no feedback index fits"), "{why}");
    assert!(why.contains("_index_feedback_design.md"), "{why}");
    // `project` has no index here: MEMORY.md is not a fallback.
    let before = folder.files();
    let (ok, _, why) = run_as(&h, &folder, "project", "x", "x", "x", &[]);
    assert!(!ok);
    assert!(why.contains("--every-session"), "{why}");
    assert!(why.contains("_index_reference.md"), "{why}");
    assert_eq!(folder.files(), before);
}

#[test]
fn memory_md_takes_a_line_only_with_every_session() {
    let h = home();
    // The wrong-index case: a folder with only MEMORY.md is not written to without the flag.
    let folder = Folder::new("- [older](older.md): an older one\n");
    refused(&h, &folder, "x", "x", "x", &[]);
    let (ok, said, why) = run(
        &h,
        &folder,
        "always",
        "every session needs it",
        "x",
        &["--every-session"],
    );
    assert!(ok, "{why}");
    assert!(said.contains("MEMORY.md"), "{said}");
    assert!(
        folder
            .read("MEMORY.md")
            .contains("(always.md): every session needs it (")
    );
    // No topic for a line that every session loads.
    let (ok, _, _) = run(
        &h,
        &folder,
        "y",
        "y",
        "x",
        &["--every-session", "--topic", "design"],
    );
    assert!(!ok);
    assert!(!folder.dir().join("y.md").exists());
}

#[test]
fn memory_md_over_what_claude_code_loads_takes_no_line() {
    let h = home();
    let long: String = (0..200)
        .map(|i| format!("- [m{i}](m{i}.md): rule {i}\n"))
        .collect();
    let folder = Folder::new(&long);
    let why = refused(
        &h,
        &folder,
        "late",
        "one too many",
        "x",
        &["--every-session"],
    );
    assert!(why.contains("over what Claude Code loads"), "{why}");
    assert_eq!(folder.read("MEMORY.md"), long);

    // Few lines, and under the byte limit alone, but the new line takes it past.
    let wide = format!("- [w](w.md): {}\n", "x".repeat(24_980));
    let folder = Folder::new(&wide);
    let why = refused(
        &h,
        &folder,
        "late",
        "one too many",
        "x",
        &["--every-session"],
    );
    assert!(why.contains("over what Claude Code loads"), "{why}");
}

#[test]
fn a_folder_that_is_not_a_memory_folder_or_not_there_is_refused() {
    let h = home();
    let folder = Folder::routed();
    let elsewhere = folder.root.path().join("notes");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::write(elsewhere.join("MEMORY.md"), "").unwrap();
    let out = h
        .brain()
        .args([
            "memory",
            "add",
            "--type",
            "reference",
            "--name",
            "x",
            "--title",
            "t",
        ])
        .args(["--description", "x", "--every-session", "--folder"])
        .arg(&elsewhere)
        .write_stdin("x")
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("not a memory folder"));
    assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 1);
    let out = h
        .brain()
        .args([
            "memory",
            "add",
            "--type",
            "reference",
            "--name",
            "x",
            "--title",
            "t",
        ])
        .args(["--description", "x", "--folder"])
        .arg(folder.root.path().join("projects/-gone/memory"))
        .write_stdin("x")
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("no such folder"));
}

#[cfg(unix)]
#[test]
fn an_index_that_is_a_link_is_never_routed_to() {
    let h = home();
    let folder = Folder::new("");
    let real = folder.root.path().join("real.md");
    fs::write(&real, "# Rules\n").unwrap();
    std::os::unix::fs::symlink(&real, folder.dir().join("_index_reference.md")).unwrap();
    let (ok, _, why) = run_as(&h, &folder, "reference", "x", "x", "x", &[]);
    assert!(!ok, "{why}");
    assert!(
        why.contains("_index_reference.md: the index is a link"),
        "{why}"
    );
    assert_eq!(fs::read_to_string(&real).unwrap(), "# Rules\n");
    assert!(!folder.dir().join("x.md").exists());
}

#[test]
fn a_name_that_is_not_a_file_name_is_refused() {
    let h = home();
    let folder = Folder::routed();
    for name in [
        "../x",
        "a/b",
        "",
        "_brain_x",
        "Memory",
        "two words",
        ".hidden",
    ] {
        let why = refused(&h, &folder, name, "x", "x", &["--topic", "design"]);
        assert!(why.contains("not a file name"), "{name}: {why}");
    }
}

#[test]
fn a_title_description_or_body_that_is_wrong_is_refused() {
    let h = home();
    let folder = Folder::routed();
    let t = ["--topic", "design"];
    assert!(refused(&h, &folder, "x", "one\ntwo", "x", &t).contains("one line"));
    assert!(refused(&h, &folder, "x", "  ", "x", &t).contains("one line"));
    assert!(refused(&h, &folder, "x", "x", " \n", &t).contains("standard input"));
    let before = folder.files();
    let out = h
        .brain()
        .args([
            "memory", "add", "--type", "feedback", "--name", "x", "--title", "a ] b",
        ])
        .args(["--description", "x", "--topic", "design", "--folder"])
        .arg(folder.dir())
        .write_stdin("x")
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("title"));
    assert_eq!(folder.files(), before);
}

#[test]
fn a_memory_that_a_file_there_covers_is_refused() {
    let h = home();
    let folder = Folder::routed();
    fs::write(
        folder.dir().join("tabs.md"),
        "---\nname: tabs\ndescription: The Person wants tabs.\nmetadata:\n  type: feedback\n---\nTabs.\n",
    )
    .unwrap();
    // A line in another index already points at `spaces`, though the file is gone.
    fs::write(
        folder.dir().join("_index_reference.md"),
        "# Tool and CI gotchas\n- [spaces](spaces.md): spaces\n",
    )
    .unwrap();
    let t = ["--topic", "design"];
    let why = refused(&h, &folder, "tabs", "something else", "x", &t);
    assert!(why.contains("tabs.md"), "{why}");
    let why = refused(&h, &folder, "indent", "the person wants tabs", "x", &t);
    assert!(why.contains("tabs.md"), "{why}");
    let why = refused(&h, &folder, "spaces", "other", "x", &t);
    assert!(why.contains("pointing at spaces.md"), "{why}");
}

#[test]
fn a_memory_that_holds_a_key_is_refused() {
    let h = home();
    let folder = Folder::routed();
    // Built here so that no secret-shaped text sits in the file.
    let body = format!("password: {}\n", ["hunter", "2hunter", "2"].concat());
    let why = refused(
        &h,
        &folder,
        "login",
        "how to log in",
        &body,
        &["--topic", "design"],
    );
    assert!(why.contains("key or password"), "{why}");
}

fn followed_with_long_index(folder: &Folder, h: &Home) {
    let dir = folder.dir();
    // Under what Claude Code loads, over what the trim keeps.
    let n = 190;
    for i in 0..n {
        let name = format!("feedback_{i:03}");
        let memory = format!(
            "---\nname: {name}\nmetadata:\n  type: feedback\n  modified: 2026-{:02}-{:02}T10:00:00Z\n---\nrule {i}\n",
            1 + i / 28,
            1 + i % 28
        );
        fs::write(dir.join(format!("{name}.md")), memory).unwrap();
    }
    let index: String = (0..n)
        .map(|i| format!("- [feedback_{i:03}](feedback_{i:03}.md): rule {i}\n"))
        .collect();
    fs::write(folder.index(), index).unwrap();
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
    let every = ["--every-session"];
    let (ok, said, why) = run(&h, &folder, "first", "no yes was given", "x", &every);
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
    let (ok, said, why) = run(&h, &folder, "second", "after the yes", "x", &every);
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

#[test]
fn memory_md_one_line_under_the_limit_takes_a_line() {
    let h = home();
    let index: String = (0..199)
        .map(|i| format!("- [m{i}](m{i}.md): r\n"))
        .collect();
    let folder = Folder::new(&index);
    let (ok, _, why) = run(&h, &folder, "last", "the 200th", "x", &["--every-session"]);
    assert!(ok, "{why}");
}

#[test]
fn a_description_with_yaml_in_it_reads_back_and_still_covers() {
    let h = home();
    let folder = Folder::routed();
    let t = ["--topic", "design"];
    for (name, description) in [
        ("colon", "use tabs: not spaces"),
        ("hash", "# is not a comment here"),
        ("quote", "the \"quoted\" one"),
        ("slash", "a back\\slash and a caf\u{e9}"),
    ] {
        let (ok, _, why) = run(&h, &folder, name, description, "x", &t);
        assert!(ok, "{why}");
        let memory = folder.read(&format!("{name}.md"));
        assert_eq!(described(&memory), description, "{memory}");
        // The same words under another name are covered by the first.
        let why = refused(&h, &folder, &format!("{name}2"), description, "x", &t);
        assert!(why.contains(&format!("{name}.md")), "{why}");
    }
}

/// A memory's `description`, as a YAML reader finds it in the front matter.
fn described(memory: &str) -> String {
    let front = memory
        .strip_prefix("---\n")
        .and_then(|m| m.split("\n---\n").next())
        .unwrap();
    let docs = yaml_rust2::YamlLoader::load_from_str(front).unwrap();
    docs[0]["description"].as_str().unwrap().to_string()
}

#[test]
fn a_stem_that_only_starts_with_the_type_and_a_topic_in_another_case_route_right() {
    let h = home();
    let folder = Folder::routed();
    fs::write(
        folder.dir().join("_index_feedbackx.md"),
        "# Design rules of another kind\n",
    )
    .unwrap();
    let (ok, said, why) = run(&h, &folder, "one", "one", "x", &["--topic", "DESIGN"]);
    assert!(ok, "{why}");
    assert!(said.contains("_index_feedback_design.md"), "{said}");
    assert_eq!(
        folder.read("_index_feedbackx.md"),
        "# Design rules of another kind\n"
    );
    // A stem in capitals is for the same type.
    fs::write(folder.dir().join("_index_Project_Lanes.md"), "# Lanes\n").unwrap();
    let (ok, said, why) = run_as(&h, &folder, "project", "two", "two", "x", &[]);
    assert!(ok, "{why}");
    assert!(said.contains("_index_Project_Lanes.md"), "{said}");
}

#[test]
fn an_empty_or_many_word_topic_is_refused() {
    let h = home();
    let folder = Folder::routed();
    for topic in ["", "  ", "ui design", "ui_design", "ui-design"] {
        let why = refused(&h, &folder, "x", "x", "x", &["--topic", topic]);
        assert!(why.contains("one word"), "{topic:?}: {why}");
    }
}

#[test]
fn a_title_that_holds_a_key_is_refused() {
    let h = home();
    let folder = Folder::routed();
    let before = folder.files();
    let title = format!("password: {}", ["hunter", "2hunter", "2"].concat());
    let out = h
        .brain()
        .args([
            "memory",
            "add",
            "--type",
            "reference",
            "--name",
            "x",
            "--title",
            &title,
        ])
        .args(["--description", "x", "--folder"])
        .arg(folder.dir())
        .write_stdin("x")
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("key or password"));
    assert_eq!(folder.files(), before);
}

#[test]
fn every_session_without_a_memory_md_is_refused() {
    let h = home();
    let folder = Folder::routed();
    fs::remove_file(folder.index()).unwrap();
    let why = refused(&h, &folder, "x", "x", "x", &["--every-session"]);
    assert!(why.contains("no such index"), "{why}");
}

#[cfg(unix)]
#[test]
fn a_memory_md_that_is_a_link_and_a_folder_that_is_a_link_are_refused() {
    let h = home();
    let folder = Folder::routed();
    let real = folder.root.path().join("real.md");
    fs::write(&real, "- [a](a.md): a\n").unwrap();
    fs::remove_file(folder.index()).unwrap();
    std::os::unix::fs::symlink(&real, folder.index()).unwrap();
    let why = refused(&h, &folder, "x", "x", "x", &["--every-session"]);
    assert!(why.contains("MEMORY.md: the index is a link"), "{why}");
    assert_eq!(fs::read_to_string(&real).unwrap(), "- [a](a.md): a\n");

    let linked = folder.root.path().join("projects/-linked");
    fs::create_dir_all(&linked).unwrap();
    std::os::unix::fs::symlink(folder.dir(), linked.join("memory")).unwrap();
    let before = folder.files();
    let out = h
        .brain()
        .args([
            "memory",
            "add",
            "--type",
            "reference",
            "--name",
            "x",
            "--title",
            "t",
        ])
        .args(["--description", "x", "--folder"])
        .arg(linked.join("memory"))
        .write_stdin("x")
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("the folder is a link"));
    assert_eq!(folder.files(), before);
}

#[test]
fn a_directory_named_like_a_memory_does_not_stop_an_add() {
    let h = home();
    let folder = Folder::routed();
    fs::create_dir(folder.dir().join("odd.md")).unwrap();
    let (ok, _, why) = run_as(&h, &folder, "reference", "fine", "fine", "x", &[]);
    assert!(ok, "{why}");
}

#[test]
fn the_index_line_carries_todays_date() {
    let h = home();
    let folder = Folder::routed();
    let today = || SystemClock.now().to_zoned(jiff::tz::TimeZone::UTC).date();
    // Either side of a midnight that passes during the run.
    let before = today();
    let (ok, _, why) = run_as(&h, &folder, "reference", "dated", "dated", "x", &[]);
    assert!(ok, "{why}");
    let after = today();
    let index = folder.read("_index_reference.md");
    let index = index.trim_end();
    assert!(
        index.ends_with(&format!("({before})")) || index.ends_with(&format!("({after})")),
        "{index}"
    );
}

#[test]
fn an_add_does_not_trim_a_folder_other_than_the_one_the_yes_was_for() {
    let h = home();
    let folder = Folder::new("");
    followed_with_long_index(&folder, &h);
    h.run(&["memory", "trim", "on"]);
    let long = fs::read_to_string(folder.index()).unwrap();
    // Following another folder, long as well, leaves the yes for the first one behind.
    let other = Folder::new("");
    followed_with_long_index(&other, &h);
    let other_long = fs::read_to_string(other.index()).unwrap();
    let (ok, said, why) = run(&h, &folder, "late", "late", "x", &["--every-session"]);
    assert!(ok, "{why}");
    assert!(!said.contains("memory trim"), "{said}");
    assert!(
        fs::read_to_string(folder.index())
            .unwrap()
            .starts_with(&long)
    );
    assert_eq!(fs::read_to_string(other.index()).unwrap(), other_long);
}

#[test]
fn an_index_that_cannot_be_read_is_named_not_skipped() {
    let h = home();
    let folder = Folder::routed();
    // Two reference indexes, one of them not a file: adding must not land silently in the other.
    fs::create_dir(folder.dir().join("_index_reference_odd.md")).unwrap();
    let (ok, _, why) = run_as(&h, &folder, "reference", "x", "x", "x", &[]);
    assert!(!ok);
    assert!(!folder.dir().join("x.md").exists());
    assert!(why.contains("_index_reference_odd.md"), "{why}");
    assert!(why.contains("cannot be read"), "{why}");
}

#[test]
fn a_trim_that_fails_after_a_good_write_is_a_warning_not_a_failure() {
    let h = home();
    let folder = Folder::new("");
    followed_with_long_index(&folder, &h);
    h.run(&["memory", "trim", "on"]);
    fs::write(h.home.path().join("data/memory-trim.json"), "not json").unwrap();
    let before = folder.read("MEMORY.md");
    let (ok, said, why) = run(&h, &folder, "kept", "kept", "x", &["--every-session"]);
    assert!(ok, "{why}");
    assert!(said.contains("the trim after it did not run"), "{said}");
    // Only the one line was added: nothing was moved.
    let after = folder.read("MEMORY.md");
    let added = after.strip_prefix(&before).expect("lines were moved");
    assert!(
        added.contains("(kept.md)") && added.lines().count() == 1,
        "{added}"
    );
    assert!(folder.dir().join("kept.md").exists());
}

#[test]
fn an_unreadable_index_stops_every_add_before_anything_is_written() {
    // A line pointing at the name could be hiding in it, so no add goes past it unseen.
    let h = home();
    let folder = Folder::routed();
    fs::create_dir(folder.dir().join("_index_feedback_odd.md")).unwrap();
    for (kind, extra) in [
        ("reference", &[][..]),
        ("feedback", &["--topic", "design"][..]),
        ("feedback", &["--every-session"][..]),
    ] {
        let (ok, _, why) = run_as(&h, &folder, kind, "x", "x", "x", extra);
        assert!(!ok);
        assert!(why.contains("_index_feedback_odd.md"), "{why}");
        assert!(why.contains("repair or remove"), "{why}");
        assert!(!folder.dir().join("x.md").exists());
    }
}

#[test]
fn a_topic_of_digits_or_non_ascii_letters_routes() {
    let h = home();
    let folder = Folder::new("");
    fs::write(folder.dir().join("_index_project_2026.md"), "# Plans\n").unwrap();
    fs::write(folder.dir().join("_index_project_caf\u{e9}.md"), "# Menu\n").unwrap();
    let (ok, said, why) = run_as(&h, &folder, "project", "a", "a", "x", &["--topic", "2026"]);
    assert!(ok, "{why}");
    assert!(said.contains("_index_project_2026.md"), "{said}");
    let (ok, said, why) = run_as(
        &h,
        &folder,
        "project",
        "b",
        "b",
        "x",
        &["--topic", "CAF\u{c9}"],
    );
    assert!(ok, "{why}");
    assert!(said.contains("_index_project_caf\u{e9}.md"), "{said}");
}

#[test]
fn the_byte_limit_counts_the_newline_a_last_line_without_one_is_given() {
    let h = home();
    let today = SystemClock.today();
    let line = format!("- [A title](e.md): e ({today})\n");
    // Exactly the limit with the line, if no newline had to be added before it.
    let pad = "x".repeat(25_000 - line.len() - "- [w](w.md): \n".len() + 1);
    let index = format!("- [w](w.md): {pad}");
    assert_eq!(index.len() + line.len(), 25_000);
    let folder = Folder::new(&index);
    let why = refused(&h, &folder, "e", "e", "x", &["--every-session"]);
    assert!(why.contains("over what Claude Code loads"), "{why}");
    // With its newline already there, the same size fits.
    let folder = Folder::new(&format!("{index}\n").replacen("x", "", 1));
    assert_eq!(folder.read("MEMORY.md").len() + line.len(), 25_000);
    let (ok, _, why) = run(&h, &folder, "e", "e", "x", &["--every-session"]);
    assert!(ok, "{why}");
}

#[test]
fn an_add_cut_short_between_its_two_writes_is_finished_by_the_next_try() {
    let h = home();
    let folder = Folder::routed();
    let t = ["--topic", "design"];
    // The state a kill leaves: the memory is written, no index has its line.
    let (ok, _, why) = run(&h, &folder, "cut", "cut short", "Words.\n", &t);
    assert!(ok, "{why}");
    let written = folder.read("cut.md");
    fs::write(
        folder.dir().join("_index_feedback_design.md"),
        "# Rules for UI and mockups\n",
    )
    .unwrap();
    // The try after it, a moment later: finished, not refused as covered.
    let (ok, said, why) = run(&h, &folder, "cut", "cut short", "Words.\n", &t);
    assert!(ok, "{why}");
    assert!(said.contains("_index_feedback_design.md"), "{said}");
    assert_eq!(folder.read("cut.md"), written);
    let index = folder.read("_index_feedback_design.md");
    assert_eq!(index.matches("(cut.md)").count(), 1, "{index}");
    // The line is there now, so a third try is covered.
    refused(&h, &folder, "cut", "cut short", "Words.\n", &t);
}

#[test]
fn a_file_of_the_name_with_other_words_is_not_finished_but_refused() {
    let h = home();
    let folder = Folder::routed();
    fs::write(
        folder.dir().join("cut.md"),
        "---\nname: cut\ndescription: \"another\"\nmetadata:\n  type: feedback\n---\n\nOther words.\n",
    )
    .unwrap();
    let why = refused(
        &h,
        &folder,
        "cut",
        "cut short",
        "Words.\n",
        &["--topic", "design"],
    );
    assert!(why.contains("cut.md"), "{why}");
}

#[test]
fn a_memory_whose_line_the_trim_moved_away_is_covered_not_finished() {
    let h = home();
    let folder = Folder::routed();
    let t = ["--topic", "design"];
    let (ok, _, why) = run(&h, &folder, "moved", "moved away", "Words.\n", &t);
    assert!(ok, "{why}");
    // The trim took the line out of the index and into a file of its own.
    fs::write(
        folder.dir().join("_index_feedback_design.md"),
        "# Rules for UI and mockups\n",
    )
    .unwrap();
    fs::write(
        folder.dir().join("_brain_feedback.md"),
        "- [A title](moved.md): moved away (2026-01-01)\n",
    )
    .unwrap();
    let why = refused(&h, &folder, "moved", "moved away", "Words.\n", &t);
    assert!(why.contains("_brain_feedback.md"), "{why}");
}

#[test]
fn the_same_name_and_description_with_other_words_is_covered_not_finished() {
    let h = home();
    let folder = Folder::routed();
    let t = ["--topic", "design"];
    let (ok, _, why) = run(
        &h,
        &folder,
        "same",
        "same description",
        "First words.\n",
        &t,
    );
    assert!(ok, "{why}");
    fs::write(
        folder.dir().join("_index_feedback_design.md"),
        "# Rules for UI and mockups\n",
    )
    .unwrap();
    let why = refused(
        &h,
        &folder,
        "same",
        "same description",
        "Other words.\n",
        &t,
    );
    assert!(why.contains("same.md"), "{why}");
}

#[test]
fn the_modified_stamp_is_a_whole_second_in_utc() {
    let h = home();
    let folder = Folder::routed();
    let (ok, _, why) = run(
        &h,
        &folder,
        "stamp",
        "a stamp",
        "Words.\n",
        &["--topic", "design"],
    );
    assert!(ok, "{why}");
    let memory = folder.read("stamp.md");
    let stamp = memory
        .lines()
        .find_map(|l| l.strip_prefix("  modified: "))
        .unwrap_or_else(|| panic!("no modified stamp: {memory}"));
    // `2026-12-20T09:30:05Z`, with no fraction of a second; every reader of the stamp takes its
    // first ten characters as the day.
    let shape = stamp.len() == 20
        && stamp.char_indices().all(|(i, c)| match i {
            4 | 7 => c == '-',
            10 => c == 'T',
            13 | 16 => c == ':',
            19 => c == 'Z',
            _ => c.is_ascii_digit(),
        });
    assert!(shape, "the stamp is not YYYY-MM-DDTHH:MM:SSZ: {stamp}");
    stamp.parse::<jiff::Timestamp>().unwrap();
}

#[test]
fn a_resumed_memory_keeps_the_stamp_of_the_add_that_was_cut_short() {
    let h = home();
    let folder = Folder::routed();
    // What an add on the first day of the year wrote before it was killed: the file, no line.
    let left = "---\nname: \"cut\"\ndescription: \"cut short\"\nmetadata:\n  type: feedback\n  modified: 2026-01-01T10:00:00Z\n---\n\nWords.\n";
    fs::write(folder.dir().join("cut.md"), left).unwrap();
    let (ok, said, why) = run(
        &h,
        &folder,
        "cut",
        "cut short",
        "Words.\n",
        &["--topic", "design"],
    );
    assert!(ok, "{why}");
    assert!(said.contains("_index_feedback_design.md"), "{said}");
    assert_eq!(folder.read("cut.md"), left);
    let index = folder.read("_index_feedback_design.md");
    assert_eq!(index.matches("(cut.md)").count(), 1, "{index}");
}

#[test]
fn two_adds_of_one_name_at_once_write_one_memory_and_one_line() {
    let h = home();
    let folder = Folder::routed();
    let add = |description: &str| {
        let mut child = h
            .command()
            .args(["memory", "add", "--type", "feedback", "--name", "race"])
            .args(["--title", "A title", "--description", description])
            .args(["--topic", "design", "--folder"])
            .arg(folder.dir())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(b"Words.\n").unwrap();
        child
    };
    // Both are running before either is waited for; which takes the lock first is left to them.
    let (first, second) = (add("one way"), add("another way"));
    let outs = [first, second].map(|c| c.wait_with_output().unwrap());
    let won: Vec<_> = outs.iter().filter(|o| o.status.success()).collect();
    assert_eq!(won.len(), 1, "{outs:?}");
    let lost = outs.iter().find(|o| !o.status.success()).unwrap();
    let why = String::from_utf8_lossy(&lost.stderr);
    assert!(why.contains("covers this already"), "{why}");
    let index = folder.read("_index_feedback_design.md");
    assert_eq!(index.matches("(race.md)").count(), 1, "{index}");
    let memory = folder.read("race.md");
    let winner = if index.contains("one way") {
        "one way"
    } else {
        "another way"
    };
    assert!(
        memory.contains(&format!("description: \"{winner}\"")),
        "{memory}\n{index}"
    );
    let others: Vec<_> = folder
        .files()
        .into_iter()
        .map(|(n, _)| n)
        .filter(|n| n.starts_with("race") || n.starts_with('.'))
        .collect();
    assert_eq!(others, ["race.md"]);
}

/// A key no one uses, built here so that no secret-shaped text sits in the file.
fn key() -> String {
    ["Kq7x", "W2mPz9"].concat()
}

#[test]
fn a_description_that_quotes_a_key_is_refused() {
    let h = home();
    let folder = Folder::routed();
    let key = key();
    for description in [
        format!("log in with api_key=\"{key}\""),
        format!("the password: \"{key}\""),
        format!("the file holds {{\"password\": \"{key}\"}}"),
    ] {
        let why = refused(
            &h,
            &folder,
            "login",
            &description,
            "x",
            &["--topic", "design"],
        );
        assert!(why.contains("key or password"), "{why}");
        assert!(!why.contains(&key), "{why}");
    }
}

#[test]
fn a_description_with_a_tab_before_its_key_is_refused() {
    let h = home();
    let folder = Folder::routed();
    let bearer = format!("send Bearer\t{}{}", key(), key().repeat(2));
    let basic = format!("send Authorization: Basic\t{}", key());
    for description in [bearer, basic] {
        let why = refused(
            &h,
            &folder,
            "login",
            &description,
            "x",
            &["--topic", "design"],
        );
        assert!(why.contains("key or password"), "{description:?}: {why}");
    }
}

#[test]
fn a_tab_in_a_description_is_written_as_a_space_and_still_covers() {
    let h = home();
    let folder = Folder::routed();
    let t = ["--topic", "design"];
    let (ok, _, why) = run(&h, &folder, "tab", "one\ttwo", "x", &t);
    assert!(ok, "{why}");
    assert_eq!(described(&folder.read("tab.md")), "one two");
    let why = refused(&h, &folder, "tab2", "one\ttwo", "x", &t);
    assert!(why.contains("tab.md"), "{why}");
    // Any other control character is no part of one line of words.
    let why = refused(&h, &folder, "esc", "one\u{1b}[31mtwo", "x", &t);
    assert!(why.contains("one line"), "{why}");
}

/// A folder of memories for the project at `work`, as Claude Code names it.
fn project_of(work: &Path) -> (tempfile::TempDir, PathBuf) {
    let projects = tempfile::tempdir().unwrap();
    let name = project_name(&work.canonicalize().unwrap());
    let dir = projects.path().join(name).join("memory");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("MEMORY.md"), "").unwrap();
    fs::write(dir.join("_index_reference.md"), "# Gotchas\n").unwrap();
    (projects, dir)
}

/// `brain memory add` of a reference memory called `x` in `folder`, whatever it is.
fn add_in(h: &Home, folder: &Path) -> std::process::Output {
    h.brain()
        .args(["memory", "add", "--type", "reference", "--name", "x"])
        .args(["--title", "t", "--description", "x", "--folder"])
        .arg(folder)
        .write_stdin("x")
        .output()
        .unwrap()
}

#[test]
fn a_project_the_person_left_out_gets_no_memory() {
    let h = home();
    let work = tempfile::tempdir().unwrap();
    let (_projects, dir) = project_of(work.path());
    // An index no add gets past: the refusal comes before the folder is read.
    fs::create_dir(dir.join("_index_odd.md")).unwrap();
    h.run(&["transcripts", "skip", work.path().to_str().unwrap()]);
    let out = add_in(&h, &dir);
    let why = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{out:?}");
    assert!(why.contains("left out"), "{why}");
    assert!(!dir.join("x.md").exists());

    h.run(&["transcripts", "unskip", work.path().to_str().unwrap()]);
    fs::remove_dir(dir.join("_index_odd.md")).unwrap();
    let out = add_in(&h, &dir);
    assert!(out.status.success(), "{out:?}");
}

#[cfg(unix)]
#[test]
fn a_left_out_project_reached_by_a_link_or_that_is_one_gets_no_memory() {
    let h = home();
    let work = tempfile::tempdir().unwrap();
    let (projects, dir) = project_of(work.path());
    let link = projects.path().join("-other");
    std::os::unix::fs::symlink(dir.parent().unwrap(), &link).unwrap();
    h.run(&["transcripts", "skip", work.path().to_str().unwrap()]);
    let out = add_in(&h, &link.join("memory"));
    let why = String::from_utf8_lossy(&out.stderr);
    assert!(why.contains("left out"), "{why}");
    assert!(!dir.join("x.md").exists());

    // The project left out is itself a link to one that is not.
    let other = tempfile::tempdir().unwrap();
    let (kept, real) = project_of(other.path());
    let name = project_name(&work.path().canonicalize().unwrap());
    let link = kept.path().join(name);
    std::os::unix::fs::symlink(real.parent().unwrap(), &link).unwrap();
    let out = add_in(&h, &link.join("memory"));
    let why = String::from_utf8_lossy(&out.stderr);
    assert!(why.contains("left out"), "{why}");
    assert!(!real.join("x.md").exists());
}

#[test]
fn a_skip_list_that_cannot_be_read_stops_the_add() {
    let h = home();
    let folder = Folder::routed();
    fs::write(
        h.home.path().join("data/brain.db"),
        "not a database".repeat(300),
    )
    .unwrap();
    let why = refused(&h, &folder, "x", "x", "x", &["--topic", "design"]);
    assert!(why.contains("left out"), "{why}");
}

#[test]
fn the_general_index_of_a_type_takes_a_memory_with_no_topic() {
    let h = home();
    let folder = Folder::routed();
    fs::write(folder.dir().join("_index_feedback.md"), "# The rest\n").unwrap();
    let (ok, said, why) = run(&h, &folder, "general", "general", "x", &[]);
    assert!(ok, "{why}");
    assert!(said.contains("_index_feedback.md"), "{said}");
    // A topic still picks the narrower one.
    let (ok, said, why) = run(&h, &folder, "ui", "ui", "x", &["--topic", "design"]);
    assert!(ok, "{why}");
    assert!(said.contains("_index_feedback_design.md"), "{said}");
}

#[test]
fn a_description_is_read_as_the_import_reads_it() {
    let h = home();
    let folder = Folder::routed();
    for (file, text) in [
        (
            "crlf.md",
            "---\r\nname: crlf\r\ndescription: windows line ends\r\n---\r\nx\r\n",
        ),
        (
            "mark.md",
            "\u{feff}---\nname: mark\ndescription: a byte order mark\n---\nx\n",
        ),
        (
            "folded.md",
            "---\nname: folded\ndescription: >\n  written over\n  two lines\n---\nx\n",
        ),
        (
            "spaced.md",
            "--- \nname: spaced\ndescription: a fence with a space\n--- \nx\n",
        ),
    ] {
        fs::write(folder.dir().join(file), text).unwrap();
    }
    for (description, file) in [
        ("Windows line ends", "crlf.md"),
        ("A byte order mark", "mark.md"),
        ("Written over two lines", "folded.md"),
        ("A fence with a space", "spaced.md"),
    ] {
        let why = refused(
            &h,
            &folder,
            "again",
            description,
            "x",
            &["--topic", "design"],
        );
        assert!(why.contains(file), "{why}");
    }
}

#[test]
fn a_name_in_brackets_that_no_link_leads_to_is_free() {
    let h = home();
    let folder = Folder::routed();
    fs::write(
        folder.dir().join("_index_reference.md"),
        "# Gotchas\n- [Indent](indent.md): replaces the old file (tabs.md)\n",
    )
    .unwrap();
    let (ok, _, why) = run(
        &h,
        &folder,
        "tabs",
        "tabs it is",
        "x",
        &["--topic", "design"],
    );
    assert!(ok, "{why}");
}

#[test]
fn a_link_to_the_name_in_any_spelling_covers_it() {
    let h = home();
    let folder = Folder::routed();
    for link in [
        "[T](Tabs.md)",
        "[T](./tabs.md)",
        "[T](<tabs.md>)",
        "[T](tabs.md \"the title\")",
        "[T](tabs.md#why)",
    ] {
        fs::write(
            folder.dir().join("_index_reference.md"),
            format!("# Gotchas\n- {link}: about tabs\n"),
        )
        .unwrap();
        let why = refused(
            &h,
            &folder,
            "tabs",
            "tabs it is",
            "x",
            &["--topic", "design"],
        );
        assert!(why.contains("pointing at tabs.md"), "{link}: {why}");
    }
}

#[cfg(unix)]
#[test]
fn an_index_that_is_a_link_is_named_whatever_index_the_line_goes_to() {
    let h = home();
    let folder = Folder::routed();
    // A line pointing at the name may be behind it, and brain reads nothing through a link.
    let real = folder.root.path().join("real.md");
    fs::write(&real, "- [x](x.md): x\n").unwrap();
    for index in ["_brain_feedback.md", "_index_project.md"] {
        let link = folder.dir().join(index);
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let why = refused(&h, &folder, "x", "other", "x", &["--topic", "design"]);
        assert!(
            why.contains(&format!("{index}: the index is a link")),
            "{why}"
        );
        fs::remove_file(link).unwrap();
    }
}

#[test]
fn a_title_or_description_that_opens_a_comment_is_refused() {
    let h = home();
    let folder = Folder::routed();
    let t = ["--topic", "design"];
    for open in ["use <!-- here", "a <!-- b --> c <!-- d"] {
        let why = refused(&h, &folder, "x", open, "x", &t);
        assert!(why.contains("<!--"), "{why}");
        let before = folder.files();
        let out = h
            .brain()
            .args(["memory", "add", "--type", "reference", "--name", "x"])
            .args(["--title", open, "--description", "x", "--folder"])
            .arg(folder.dir())
            .write_stdin("x")
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("<!--"));
        assert_eq!(folder.files(), before);
    }
    let (ok, _, why) = run(&h, &folder, "closed", "a <!-- b --> c", "x", &t);
    assert!(ok, "{why}");
}

#[test]
fn a_memory_over_the_note_limit_is_refused_and_the_limit_named() {
    let h = home();
    let folder = Folder::routed();
    let cap = brain_note::MAX_NOTE_BYTES as usize;
    // Over it on its own, over it only in trailing space, and over it once its front is added.
    for body in [
        "a".repeat(cap + 1),
        format!("a{}", " ".repeat(cap)),
        "a".repeat(cap),
    ] {
        let why = refused(&h, &folder, "big", "big", &body, &["--topic", "design"]);
        assert!(why.contains("at most 2 MiB"), "{why}");
    }
}

#[test]
fn standard_input_is_read_no_further_than_the_note_limit() {
    let h = home();
    let folder = Folder::routed();
    let mut child = h
        .command()
        .args(["memory", "add", "--type", "reference", "--name", "x"])
        .args(["--title", "t", "--description", "x", "--folder"])
        .arg(folder.dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut pipe = child.stdin.take().unwrap();
    let block = vec![b' '; 1 << 20];
    // A reader with a limit goes away; one without takes all of it.
    let cut = (0..8).any(|_| pipe.write_all(&block).is_err());
    drop(pipe);
    assert!(!child.wait().unwrap().success());
    assert!(cut, "brain read 8 MiB of standard input");
}

#[cfg(unix)]
#[test]
fn a_folder_that_is_a_link_is_refused_however_its_path_ends() {
    let h = home();
    let folder = Folder::routed();
    let linked = folder.root.path().join("projects/-linked");
    fs::create_dir_all(&linked).unwrap();
    std::os::unix::fs::symlink(folder.dir(), linked.join("memory")).unwrap();
    let before = folder.files();
    for end in ["memory/", "memory/.", "memory//./"] {
        let out = add_in(&h, &linked.join(end));
        let why = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{end}");
        assert!(why.contains("the folder is a link"), "{end}: {why}");
        assert_eq!(folder.files(), before);
    }
    // Down into the folder the link leads to and up again.
    fs::create_dir(folder.dir().join("sub")).unwrap();
    let out = add_in(&h, &linked.join("memory/sub/.."));
    let why = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    assert!(why.contains("has `..` in its path"), "{why}");
    assert!(!folder.dir().join("x.md").exists());
}

#[cfg(unix)]
#[test]
fn a_folder_with_two_dots_in_its_path_is_refused() {
    let h = home();
    let folder = Folder::routed();
    // Through a linked memory folder and back to its name, the path ends in no link.
    let linked = folder.root.path().join("projects/-linked");
    fs::create_dir_all(&linked).unwrap();
    std::os::unix::fs::symlink(folder.dir(), linked.join("memory")).unwrap();
    // The same through a project the person left out, which is a link to one that is not.
    let work = tempfile::tempdir().unwrap();
    let skipped = folder
        .root
        .path()
        .join("projects")
        .join(project_name(&work.path().canonicalize().unwrap()));
    std::os::unix::fs::symlink(folder.dir().parent().unwrap(), &skipped).unwrap();
    h.run(&["transcripts", "skip", work.path().to_str().unwrap()]);
    let before = folder.files();
    for given in [
        linked.join("memory/../memory"),
        skipped.join("memory/../memory"),
        folder.dir().join("../memory"),
    ] {
        let out = add_in(&h, &given);
        let why = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{}", given.display());
        assert!(why.contains("has `..` in its path"), "{why}");
        assert_eq!(folder.files(), before);
    }
}

#[cfg(unix)]
#[test]
fn a_project_that_is_a_link_gets_no_memory() {
    let h = home();
    let folder = Folder::routed();
    let link = folder.root.path().join("projects/-linked");
    std::os::unix::fs::symlink(folder.dir().parent().unwrap(), &link).unwrap();
    let before = folder.files();
    for end in ["memory", "memory/", "memory/."] {
        let out = add_in(&h, &link.join(end));
        let why = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{end}");
        assert!(why.contains("the project's folder is a link"), "{why}");
        assert_eq!(folder.files(), before);
    }
}

#[test]
fn an_every_session_line_stays_through_the_trim_beside_older_ones_with_no_day() {
    let h = home();
    let folder = Folder::new("");
    followed_with_long_index(&folder, &h);
    // As a session writes them by hand: no `modified`, which the trim takes for the newest.
    for i in 0..190 {
        fs::write(
            folder.dir().join(format!("feedback_{i:03}.md")),
            format!("---\nname: feedback_{i:03}\ntype: feedback\n---\nrule {i}\n"),
        )
        .unwrap();
    }
    let long = folder.read("MEMORY.md");
    h.run(&["memory", "trim", "on"]);
    fs::write(folder.index(), &long).unwrap();
    let (ok, said, why) = run(&h, &folder, "stays", "stays", "x", &["--every-session"]);
    assert!(ok, "{why}");
    assert!(said.contains("memory trim: "), "{said}");
    let index = folder.read("MEMORY.md");
    assert!(index.lines().count() < 155, "{index}");
    assert!(index.contains("(stays.md)"), "{index}");
    assert!(folder.read("stays.md").contains("\n  pinned: true\n"));
    // Only what every session needs is pinned.
    fs::write(folder.dir().join("_index_reference.md"), "# Gotchas\n").unwrap();
    let (ok, _, why) = run_as(&h, &folder, "reference", "ci", "ci", "x", &[]);
    assert!(ok, "{why}");
    assert!(!folder.read("ci.md").contains("pinned"));
}

#[test]
fn a_memory_folder_with_a_trailing_slash_or_named_from_inside_is_taken() {
    let h = home();
    let folder = Folder::routed();
    let out = add_in(&h, &folder.dir().join(""));
    assert!(out.status.success(), "{out:?}");
    let out = h
        .brain()
        .current_dir(folder.dir())
        .args(["memory", "add", "--type", "reference", "--name", "y"])
        .args(["--title", "t", "--description", "y", "--folder", "."])
        .write_stdin("y")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
}

#[test]
fn an_add_to_an_index_file_trims_nothing() {
    let h = home();
    let folder = Folder::new("");
    followed_with_long_index(&folder, &h);
    h.run(&["memory", "trim", "on"]);
    fs::write(folder.dir().join("_index_reference.md"), "# Gotchas\n").unwrap();
    // A session writes its index long again; a line in another index is no cause to trim it.
    let long: String = (0..190)
        .map(|i| format!("- [feedback_{i:03}](feedback_{i:03}.md): rule {i}\n"))
        .collect();
    fs::write(folder.index(), &long).unwrap();
    let (ok, said, why) = run_as(&h, &folder, "reference", "ci", "ci", "x", &[]);
    assert!(ok, "{why}");
    assert!(!said.contains("memory trim"), "{said}");
    assert_eq!(folder.read("MEMORY.md"), long);
}

#[test]
fn an_add_trims_only_the_project_it_wrote_in() {
    let h = home();
    let folder = Folder::new("");
    followed_with_long_index(&folder, &h);
    h.run(&["memory", "trim", "on"]);
    let long: String = (0..190)
        .map(|i| format!("- [feedback_{i:03}](feedback_{i:03}.md): rule {i}\n"))
        .collect();
    fs::write(folder.index(), &long).unwrap();
    // A folder brain does not follow.
    let apart = Folder::new("");
    let every = ["--every-session"];
    let (ok, said, why) = run(&h, &apart, "a", "a", "x", &every);
    assert!(ok, "{why}");
    assert!(!said.contains("memory trim"), "{said}");
    assert_eq!(folder.read("MEMORY.md"), long);
    // Another project of the followed folder.
    let beside = folder.root.path().join("projects/-loom/memory");
    fs::create_dir_all(&beside).unwrap();
    fs::write(beside.join("MEMORY.md"), "").unwrap();
    let out = h
        .brain()
        .args(["memory", "add", "--type", "reference", "--name", "x"])
        .args(["--title", "t", "--description", "x", "--every-session"])
        .arg("--folder")
        .arg(&beside)
        .write_stdin("x")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(folder.read("MEMORY.md"), long);
}

#[test]
fn an_add_before_brain_is_set_up_does_not_speak_of_the_trim() {
    let h = Home::new();
    let folder = Folder::new("");
    let (ok, said, why) = run(&h, &folder, "a", "a", "x", &["--every-session"]);
    assert!(ok, "{why}");
    assert!(!said.contains("trim"), "{said}");
    assert!(!said.contains("not set up"), "{said}");
}

#[test]
fn a_memory_md_in_another_case_is_an_index_too() {
    let h = home();
    let folder = Folder::routed();
    fs::remove_file(folder.index()).unwrap();
    fs::write(
        folder.dir().join("memory.md"),
        "- [spaces](spaces.md): spaces\n",
    )
    .unwrap();
    let why = refused(&h, &folder, "spaces", "other", "x", &["--topic", "design"]);
    assert!(why.contains("memory.md pointing at spaces.md"), "{why}");
    // Where the file system folds case that file is MEMORY.md; elsewhere no session loads it.
    let folds = folder.index().is_file();
    let (ok, _, why) = run(&h, &folder, "tabs", "tabs", "x", &["--every-session"]);
    assert_eq!(ok, folds, "{why}");
    assert_eq!(folder.read("memory.md").contains("(tabs.md)"), folds);
}

#[test]
fn a_topic_finds_an_index_whose_name_has_a_hyphen() {
    let h = home();
    let folder = Folder::routed();
    for index in ["_index_feedback_ui-motion.md", "_index_feedback-print.md"] {
        fs::write(folder.dir().join(index), "# Rules\n").unwrap();
    }
    for (topic, index) in [
        ("motion", "_index_feedback_ui-motion.md"),
        ("print", "_index_feedback-print.md"),
    ] {
        let (ok, said, why) = run(&h, &folder, topic, topic, "x", &["--topic", topic]);
        assert!(ok, "{topic}: {why}");
        assert!(said.contains(index), "{said}");
    }
}

#[test]
fn an_add_that_waits_for_the_trim_routes_by_the_indexes_it_leaves() {
    let h = home();
    let folder = Folder::routed();
    let gate = h.home.path().join("gate");
    let waiting = gate.with_extension("waiting");
    fs::write(&gate, "").unwrap();
    let held = [("BRAIN_TEST_ADD_LOCK_GATE", &*gate)];
    let mut child = started(&h, &folder.dir(), "x", &[], &held);
    child.stdin.take().unwrap().write_all(b"x").unwrap();
    until("the add at the lock", &mut child, |_| waiting.exists());
    fs::rename(
        folder.dir().join("_index_reference.md"),
        folder.dir().join("_index_reference_tools.md"),
    )
    .unwrap();
    fs::remove_file(&waiting).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(
        folder
            .read("_index_reference_tools.md")
            .contains("(x.md): x (")
    );
}

#[test]
fn a_file_whose_body_differs_in_a_line_like_the_stamp_is_not_finished() {
    let h = home();
    let folder = Folder::routed();
    let left = "---\nname: \"cut\"\ndescription: \"cut short\"\nmetadata:\n  type: feedback\n  modified: 2026-01-01T10:00:00Z\n---\n\nThe front holds:\n  modified: one\n";
    fs::write(folder.dir().join("cut.md"), left).unwrap();
    let why = refused(
        &h,
        &folder,
        "cut",
        "cut short",
        "The front holds:\n  modified: two\n",
        &["--topic", "design"],
    );
    assert!(why.contains("cut.md"), "{why}");
}

#[test]
fn two_descriptions_with_no_letters_are_the_same_only_when_written_the_same() {
    let h = home();
    let folder = Folder::routed();
    let t = ["--topic", "design"];
    let (ok, _, why) = run(&h, &folder, "arrows", "=> =>", "x", &t);
    assert!(ok, "{why}");
    let (ok, _, why) = run(&h, &folder, "marks", "?!", "x", &t);
    assert!(ok, "{why}");
    let why = refused(&h, &folder, "marks2", "?!", "x", &t);
    assert!(why.contains("marks.md"), "{why}");
}

#[test]
fn a_name_that_yaml_reads_as_something_else_is_written_as_a_string() {
    let h = home();
    let folder = Folder::routed();
    for name in ["true", "null", "2026", "2026-12-20", "1e5"] {
        let (ok, _, why) = run(
            &h,
            &folder,
            name,
            &format!("about {name}"),
            "x",
            &["--topic", "design"],
        );
        assert!(ok, "{why}");
        let memory = folder.read(&format!("{name}.md"));
        let front = memory
            .strip_prefix("---\n")
            .and_then(|m| m.split("\n---\n").next())
            .unwrap();
        let docs = yaml_rust2::YamlLoader::load_from_str(front).unwrap();
        assert_eq!(docs[0]["name"].as_str(), Some(name), "{memory}");
        // YAML 1.1 reads a bare day as a date, which the reader above does not.
        assert!(memory.contains(&format!("name: \"{name}\"\n")), "{memory}");
    }
}

#[test]
fn the_day_in_the_line_is_the_clocks() {
    let h = home();
    let folder = Folder::routed();
    // `--now` stops the clock and reads it in UTC, whatever zone the computer is in.
    let out = h
        .brain()
        .env("TZ", "Pacific/Auckland")
        .args(["--now", "2026-03-04T23:30:00Z", "memory", "add"])
        .args(["--type", "reference", "--name", "x", "--title", "t"])
        .args(["--description", "x", "--folder"])
        .arg(folder.dir())
        .write_stdin("x")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let index = folder.read("_index_reference.md");
    assert!(index.ends_with("x (2026-03-04)\n"), "{index}");
}

#[test]
fn a_file_named_memory_is_called_what_it_is() {
    let h = home();
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("memory");
    fs::write(&file, "x").unwrap();
    let out = add_in(&h, &file);
    let why = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    assert!(why.contains("not a memory folder"), "{why}");
}

/// `brain memory add` of a reference memory called `name`, with `title`, in `folder`.
fn titled(h: &Home, folder: &Folder, name: &str, title: &str, description: &str) -> (bool, String) {
    let out = h
        .brain()
        .args(["memory", "add", "--type", "reference", "--name", name])
        .args(["--title", title, "--description", description, "--folder"])
        .arg(folder.dir())
        .write_stdin("x")
        .output()
        .unwrap();
    let why = String::from_utf8_lossy(&out.stderr).into_owned();
    (out.status.success(), why)
}

/// `brain memory add` of a memory called `name` with `extra` arguments, running, its standard
/// input open and nothing on it yet.
fn started(h: &Home, folder: &Path, name: &str, extra: &[&str], env: &[(&str, &Path)]) -> Child {
    h.command()
        .args(["memory", "add", "--type", "reference", "--name", name])
        .args(["--title", "t", "--description", name])
        .args(extra)
        .arg("--folder")
        .arg(folder)
        .envs(env.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

/// Waits for `done`, or stops the child and fails.
fn until(what: &str, child: &mut Child, mut done: impl FnMut(&mut Child) -> bool) {
    let started = Instant::now();
    while !done(child) {
        if started.elapsed() > Duration::from_secs(30) {
            let _ = child.kill();
            panic!("not within 30 seconds: {what}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn an_index_or_a_memory_that_ends_in_md_in_capitals_is_read() {
    let h = home();
    let folder = Folder::new("");
    fs::write(folder.dir().join("_INDEX_Reference.MD"), "# Gotchas\n").unwrap();
    let (ok, said, why) = run_as(&h, &folder, "reference", "one", "one", "x", &[]);
    assert!(ok, "{why}");
    assert!(said.contains("_INDEX_Reference.MD"), "{said}");
    // What is in a file, a name or an index with that end counts too.
    let front = "---\nname: old\ndescription: an old one\n---\nx\n";
    fs::write(folder.dir().join("Old.MD"), front).unwrap();
    fs::write(folder.dir().join("_brain_user.MD"), "- [t](moved.md): t\n").unwrap();
    for (name, description, covers) in [
        ("old", "another", "Old.MD"),
        ("new", "An old one", "Old.MD"),
        ("moved", "moved", "_brain_user.MD"),
    ] {
        let (ok, _, why) = run_as(&h, &folder, "reference", name, description, "x", &[]);
        assert!(!ok, "{name}");
        assert!(why.contains(covers), "{name}: {why}");
        assert!(why.contains("covers this already"), "{name}: {why}");
    }
}

#[test]
fn a_name_that_something_unreadable_has_is_covered() {
    let h = home();
    let folder = Folder::routed();
    fs::create_dir(folder.dir().join("folder.md")).unwrap();
    fs::write(folder.dir().join("bytes.md"), [0xff, 0xfe]).unwrap();
    fs::write(folder.dir().join("CASE.md"), [0xff, 0xfe]).unwrap();
    for (name, taken) in [
        ("folder", "folder.md"),
        ("bytes", "bytes.md"),
        ("case", "CASE.md"),
    ] {
        let (ok, _, why) = run_as(&h, &folder, "reference", name, name, "x", &[]);
        assert!(!ok, "{name}");
        let said = format!("{taken}: it covers this already");
        assert!(why.contains(&said), "{name}: {why}");
    }
    assert_eq!(
        folder.read("_index_reference.md"),
        "# Tool and CI gotchas\n"
    );
}

#[cfg(unix)]
#[test]
fn a_link_of_the_name_is_covered_and_never_finished() {
    let h = home();
    let folder = Folder::routed();
    // The link leads to the very words an add that was cut short would have left.
    let left = "---\nname: \"cut\"\ndescription: \"cut\"\nmetadata:\n  type: reference\n  modified: 2026-01-01T10:00:00Z\n---\n\nx\n";
    let real = folder.root.path().join("real.md");
    fs::write(&real, left).unwrap();
    std::os::unix::fs::symlink(&real, folder.dir().join("cut.md")).unwrap();
    let (ok, _, why) = run_as(&h, &folder, "reference", "cut", "cut", "x", &[]);
    assert!(!ok);
    assert!(why.contains("cut.md: it covers this already"), "{why}");
}

#[test]
fn of_several_files_that_cover_a_memory_the_first_by_name_is_named() {
    let h = home();
    let folder = Folder::routed();
    for i in (10..40).rev() {
        fs::write(
            folder.dir().join(format!("m{i}.md")),
            "---\nname: m\ndescription: the same\n---\nx\n",
        )
        .unwrap();
    }
    let (ok, _, why) = run_as(&h, &folder, "reference", "new", "the same", "x", &[]);
    assert!(!ok);
    assert!(why.contains("m10.md: it covers"), "{why}");
}

#[test]
fn a_title_with_a_control_character_is_refused_and_a_tab_in_one_is_a_space() {
    let h = home();
    let folder = Folder::routed();
    let before = folder.files();
    for title in ["one\u{1b}[2Jtwo", "one\u{7}two", "one\u{85}two"] {
        let (ok, why) = titled(&h, &folder, "x", title, "x");
        assert!(!ok, "{title:?}");
        assert!(why.contains("control characters"), "{why}");
        assert_eq!(folder.files(), before);
    }
    let (ok, why) = titled(&h, &folder, "x", "one\ttwo", "x");
    assert!(ok, "{why}");
    let index = folder.read("_index_reference.md");
    assert!(index.contains("- [one two](x.md): x ("), "{index}");
}

#[test]
fn a_title_whose_index_line_reads_as_a_key_is_refused_and_says_so() {
    let h = home();
    let folder = Folder::routed();
    let before = folder.files();
    for title in ["Token: TTL", "Reset a password: steps"] {
        let (ok, why) = titled(&h, &folder, "session-notes", title, "how long one lasts");
        assert!(!ok, "{title}");
        assert!(why.contains("the index line"), "{title}: {why}");
        assert!(why.contains("reword the title or the description"), "{why}");
        assert_eq!(folder.files(), before);
    }
    // One that holds a key in its own words is told so.
    let (ok, why) = titled(&h, &folder, "x", &format!("api_key={}", key()), "x");
    assert!(!ok);
    assert!(!why.contains("the index line"), "{why}");
}

#[test]
fn a_topic_that_fits_the_general_index_and_another_is_asked_about() {
    let h = home();
    let folder = Folder::routed();
    fs::write(
        folder.dir().join("_index_feedback.md"),
        "# Everything but design\n",
    )
    .unwrap();
    let why = refused(&h, &folder, "x", "x", "x", &["--topic", "design"]);
    assert!(why.contains("more than one feedback index"), "{why}");
    assert!(why.contains("_index_feedback_design.md"), "{why}");
    // No word need pick the general one, so the way to it is said, here and where none fits.
    let way = "or leave --topic out for _index_feedback.md";
    assert!(why.contains(way), "{why}");
    let why = refused(&h, &folder, "x", "x", "x", &["--topic", "plumbing"]);
    assert!(why.contains(way), "{why}");
    let (ok, said, why) = run(&h, &folder, "x", "x", "x", &[]);
    assert!(ok, "{why}");
    assert!(said.contains("_index_feedback.md"), "{said}");
}

#[test]
fn an_index_with_windows_line_ends_keeps_them() {
    let h = home();
    let folder = Folder::routed();
    // With an end on its last line, and with none.
    for (name, index) in [
        ("one", "# Gotchas\r\n- [a](a.md): a\r\n"),
        ("two", "# Gotchas\r\n- [a](a.md): a"),
    ] {
        fs::write(folder.dir().join("_index_reference.md"), index).unwrap();
        let (ok, _, why) = run_as(&h, &folder, "reference", name, name, "x", &[]);
        assert!(ok, "{why}");
        let after = folder.read("_index_reference.md");
        assert_eq!(after.matches("\r\n").count(), 3, "{after:?}");
        assert_eq!(after.matches('\n').count(), 3, "{after:?}");
        assert!(after.ends_with(")\r\n"), "{after:?}");
    }
}

#[test]
fn a_refusal_to_route_has_no_empty_line_and_no_empty_brackets() {
    let h = home();
    let folder = Folder::new("");
    let why = refused(&h, &folder, "x", "x", "x", &[]);
    assert!(why.contains("it has no `_index_` file"), "{why}");
    assert!(!why.trim_end().contains("\n\n"), "{why}");
    for (index, text) in [
        ("_index_feedback_a.md", ""),
        ("_index_feedback_b.md", "#\nrules\n"),
    ] {
        fs::write(folder.dir().join(index), text).unwrap();
    }
    let why = refused(&h, &folder, "x", "x", "x", &[]);
    assert!(why.contains("  _index_feedback_a.md\n"), "{why}");
    assert!(why.contains("  _index_feedback_b.md\n"), "{why}");
    assert!(!why.contains("()"), "{why}");
}

#[test]
fn an_accent_written_as_a_mark_of_its_own_is_the_same_letter() {
    let h = home();
    let folder = Folder::new("");
    let (whole, apart) = ("caf\u{e9}", "cafe\u{301}");
    for index in [apart, "menu"] {
        fs::write(
            folder.dir().join(format!("_index_reference_{index}.md")),
            "# x\n",
        )
        .unwrap();
    }
    for (name, topic) in [("one", whole), ("two", apart)] {
        let extra = ["--topic", topic];
        let (ok, said, why) = run_as(&h, &folder, "reference", name, name, "x", &extra);
        assert!(ok, "{name}: {why}");
        assert!(said.contains("_index_reference_caf"), "{said}");
    }
    let extra = ["--topic", "menu"];
    let (ok, _, why) = run_as(&h, &folder, "reference", "three", whole, "x", &extra);
    assert!(ok, "{why}");
    let (ok, _, why) = run_as(&h, &folder, "reference", "four", apart, "x", &extra);
    assert!(!ok, "the same words were written twice");
    assert!(why.contains("three.md"), "{why}");
}

#[test]
fn the_day_in_the_line_is_the_day_of_the_stamp() {
    let h = home();
    let folder = Folder::routed();
    // At any time of day the date in one of these is not the date in UTC.
    for (name, zone) in [("east", "Pacific/Kiritimati"), ("west", "Etc/GMT+12")] {
        let out = h
            .brain()
            .env("TZ", zone)
            .args(["memory", "add", "--type", "reference", "--name", name])
            .args(["--title", "t", "--description", name, "--folder"])
            .arg(folder.dir())
            .write_stdin("x")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let memory = folder.read(&format!("{name}.md"));
        let stamp = memory.lines().find_map(|l| l.strip_prefix("  modified: "));
        let day = &stamp.unwrap()[..10];
        let index = folder.read("_index_reference.md");
        assert!(index.ends_with(&format!("{name} ({day})\n")), "{index}");
    }
}

#[test]
fn a_wrong_call_is_refused_before_standard_input_is_read() {
    let h = home();
    let folder = Folder::routed();
    let gone = folder.root.path().join("projects/-gone/memory");
    for (dir, name, says) in [
        (folder.dir(), "../x", "not a file name"),
        (gone, "x", "no such folder"),
    ] {
        // Its standard input stays open, so one that reads it first waits for good.
        let mut child = started(&h, &dir, name, &[], &[]);
        until("the refusal", &mut child, |c| {
            c.try_wait().unwrap().is_some()
        });
        let out = child.wait_with_output().unwrap();
        assert!(!out.status.success());
        let why = String::from_utf8_lossy(&out.stderr);
        assert!(why.contains(says), "{why}");
    }
}

#[test]
fn an_add_holds_the_lock_until_its_trim_is_done() {
    let h = home();
    let folder = Folder::new("");
    followed_with_long_index(&folder, &h);
    h.run(&["memory", "trim", "on"]);
    // One line short of what loads, so only the trim makes room for a second add.
    let long: String = (0..199)
        .map(|i| format!("- [feedback_{i:03}](feedback_{i:03}.md): rule {i}\n"))
        .collect();
    fs::write(folder.index(), long).unwrap();
    let gate = h.home.path().join("gate");
    let waiting = gate.with_extension("waiting");
    fs::write(&gate, "").unwrap();
    let every = ["--every-session"];
    let held = [("BRAIN_TEST_ADD_WRITTEN_GATE", &*gate)];
    let mut first = started(&h, &folder.dir(), "first", &every, &held);
    first.stdin.take().unwrap().write_all(b"x").unwrap();
    until("the first add's line", &mut first, |_| waiting.exists());
    assert!(folder.read("MEMORY.md").contains("(first.md)"));
    let lock = h.home.path().join("data/memory-trim.lock");
    let free = Lock::try_acquire(&lock).unwrap().is_some();
    let mut second = started(&h, &folder.dir(), "second", &every, &[]);
    second.stdin.take().unwrap().write_all(b"x").unwrap();
    fs::remove_file(&waiting).unwrap();
    let outs = [first, second].map(|c| c.wait_with_output().unwrap());
    assert!(!free, "the lock was free between the line and its trim");
    assert!(outs.iter().all(|o| o.status.success()), "{outs:?}");
    let index = folder.read("MEMORY.md");
    assert!(
        index.contains("(first.md)") && index.contains("(second.md)"),
        "{index}"
    );
}
