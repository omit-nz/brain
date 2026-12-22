//! Which index a line goes to, and what in the folder already covers a memory.

use super::*;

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
fn every_session_without_a_memory_md_is_refused() {
    let h = home();
    let folder = Folder::routed();
    fs::remove_file(folder.index()).unwrap();
    let why = refused(&h, &folder, "x", "x", "x", &["--every-session"]);
    assert!(why.contains("no such index"), "{why}");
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
    // The line has the day it was added, not the memory's.
    assert!(!index.contains("2026-01-01"), "{index}");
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
    // It has the lock and has read no index yet, as when the trim has just let the lock go.
    until("the add with the lock", &mut child, |_| waiting.exists());
    let lock = h.home.path().join("data/memory-trim.lock");
    let free = Lock::try_acquire(&lock).unwrap().is_some();
    fs::rename(
        folder.dir().join("_index_reference.md"),
        folder.dir().join("_index_reference_tools.md"),
    )
    .unwrap();
    fs::remove_file(&waiting).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(!free, "the lock was free while the add was to route");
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
