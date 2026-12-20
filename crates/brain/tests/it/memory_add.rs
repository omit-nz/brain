//! `brain memory add`: a memory and its index line are written together, and nothing is written
//! for one that is wrong.

use std::fs;
use std::path::PathBuf;

use brain_platform::clock::{Clock, SystemClock};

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
        "---\nname: tabs-over-spaces\ndescription: \"the person wants tabs\"\nmetadata:\n  type: feedback\n  modified: "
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
    refused(&h, &folder, "x", "x", "x", &["--every-session"]);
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
    assert!(String::from_utf8_lossy(&out.stderr).contains("a link"));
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
    // Either side of a midnight that passes during the run.
    let before = SystemClock.today();
    let (ok, _, why) = run_as(&h, &folder, "reference", "dated", "dated", "x", &[]);
    assert!(ok, "{why}");
    let after = SystemClock.today();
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
    let left = "---\nname: cut\ndescription: \"cut short\"\nmetadata:\n  type: feedback\n  modified: 2026-01-01T10:00:00Z\n---\n\nWords.\n";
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
    use std::io::Write as _;
    use std::process::Stdio;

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
