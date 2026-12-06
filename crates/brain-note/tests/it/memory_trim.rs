use std::collections::{BTreeMap, HashMap};

use brain_note::memory_trim::{BrainFiles, Facts, Group, MOST_BYTES, MOST_LINES, plan, undo};
use jiff::civil::{Date, date};

#[derive(Default)]
struct Memories(HashMap<String, Facts>);

impl Memories {
    fn add(&mut self, name: &str, group: Option<Group>, day: Option<Date>) {
        let facts = Facts {
            group,
            day,
            pinned: false,
        };
        self.0.insert(name.to_string(), facts);
    }

    fn of(&self) -> impl Fn(&str) -> Option<Facts> + '_ {
        |name| self.0.get(name).copied()
    }
}

fn line(name: &str) -> String {
    format!("- [{name}]({name}.md): what {name} says\n")
}

/// An index of `n` feedback entries, one a day, the first the oldest.
fn feedback(n: usize) -> (String, Memories) {
    let mut memories = Memories::default();
    let mut index = String::new();
    for i in 0..n {
        let name = format!("feedback_{i:03}");
        let day = date(2026, 1, 1).saturating_add(jiff::Span::new().days(i as i64));
        memories.add(&format!("{name}.md"), Some(Group::Feedback), Some(day));
        index.push_str(&line(&name));
    }
    (index, memories)
}

fn lines(text: &str) -> usize {
    text.split_inclusive('\n').count()
}

/// How often each line is in `texts`.
fn counted<'a>(texts: impl IntoIterator<Item = &'a str>) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    for line in texts.into_iter().flat_map(str::lines) {
        *out.entry(line.to_string()).or_default() += 1;
    }
    out
}

fn assert_every_line_kept(before: &str, index: &str, files: &BrainFiles) {
    let after = counted(std::iter::once(index).chain(files.values().map(String::as_str)));
    for (line, n) in counted([before]) {
        assert!(after.get(&line) >= Some(&n), "lost: {line}");
    }
}

/// The folder's brain files after a plan's changes.
fn apply(files: &BrainFiles, changed: &BTreeMap<Group, Option<String>>) -> BrainFiles {
    let mut out = files.clone();
    for (group, text) in changed {
        match text {
            Some(text) => out.insert(*group, text.clone()),
            None => out.remove(group),
        };
    }
    out
}

#[test]
fn an_index_under_the_trigger_is_left_alone() {
    let (index, memories) = feedback(MOST_LINES);
    assert_eq!(plan(&index, &BrainFiles::new(), &memories.of()), None);
}

#[test]
fn an_index_over_the_trigger_comes_under_both_targets() {
    let (index, memories) = feedback(MOST_LINES + 1);
    let plan = plan(&index, &BrainFiles::new(), &memories.of()).unwrap();
    assert_eq!(lines(&plan.index), 135);
    assert!(plan.index.len() <= 16_500);
    assert!(!plan.over);
    let files = apply(&BrainFiles::new(), &plan.files);
    assert_every_line_kept(&index, &plan.index, &files);
    // 156 lines, and the pointer: 22 entries leave, the oldest.
    assert_eq!(plan.moved, 22);
    let moved = &files[&Group::Feedback];
    assert!(moved.contains("(feedback_000.md)") && moved.contains("(feedback_021.md)"));
    assert!(plan.index.contains("(feedback_022.md)"));
    let first = plan.index.lines().next().unwrap();
    assert!(first.contains("(_brain_feedback.md)"), "{first}");
}

#[test]
fn bytes_alone_set_it_off() {
    let mut memories = Memories::default();
    let mut index = String::new();
    for i in 0..100 {
        let name = format!("project_{i:03}.md");
        memories.add(&name, Some(Group::Project), Some(date(2026, 1, 1)));
        index.push_str(&format!("- [{i}]({name}): {}\n", "x".repeat(200)));
    }
    assert!(index.len() > MOST_BYTES);
    let plan = plan(&index, &BrainFiles::new(), &memories.of()).unwrap();
    assert!(plan.index.len() <= 16_500, "{}", plan.index.len());
    // A day's tie goes in index order.
    assert!(!plan.index.contains("(project_000.md)"));
    assert!(plan.index.contains("(project_099.md)"));
}

#[test]
fn a_second_pass_changes_nothing() {
    let (index, memories) = feedback(190);
    let first = plan(&index, &BrainFiles::new(), &memories.of()).unwrap();
    let files = apply(&BrainFiles::new(), &first.files);
    assert_eq!(plan(&first.index, &files, &memories.of()), None);
}

#[test]
fn what_may_not_move_stays_and_undated_goes_last() {
    let (mut index, mut memories) = feedback(150);
    memories.add("user_me.md", None, Some(date(2020, 1, 1)));
    memories.add("kept.md", Some(Group::Feedback), Some(date(2020, 1, 1)));
    memories.0.get_mut("kept.md").unwrap().pinned = true;
    memories.add("undated.md", Some(Group::Feedback), None);
    memories.add("nested.md", Some(Group::Feedback), Some(date(2020, 1, 1)));
    memories.add("fenced.md", Some(Group::Feedback), Some(date(2020, 1, 1)));
    memories.add("hidden.md", Some(Group::Feedback), Some(date(2020, 1, 1)));
    let stay = [
        "# Rules\n",
        "- [me](user_me.md): who\n",
        "- [kept](kept.md): pinned\n",
        "- [undated](undated.md): no day\n",
        "- [nested](nested.md): holds one\n",
        "  - [me](user_me.md): under it\n",
        "- [gone](gone.md): no such memory\n",
        "- [area](_index_project.md): a hand file\n",
        "- [web](https://example.com/a.md): elsewhere\n",
        "```\n",
        "- [fenced](fenced.md): in a fence\n",
        "```\n",
        "<!--\n",
        "- [hidden](hidden.md): in a comment\n",
        "-->\n",
    ];
    index.insert_str(0, &stay.concat());
    let plan = plan(&index, &BrainFiles::new(), &memories.of()).unwrap();
    for kept in stay {
        assert!(plan.index.contains(kept), "{kept}");
    }
    assert!(plan.moved > 0);
    assert_every_line_kept(&index, &plan.index, &apply(&BrainFiles::new(), &plan.files));
}

#[test]
fn continuation_lines_and_crlf_move_whole() {
    let (index, memories) = feedback(170);
    let index = index
        .replacen("says\n", "says\n  and a second line\n", 1)
        .replace('\n', "\r\n");
    let index = index.trim_end_matches("\r\n");
    let plan = plan(index, &BrainFiles::new(), &memories.of()).unwrap();
    let moved = &plan.files[&Group::Feedback].clone().unwrap();
    assert!(
        moved.contains("what feedback_000 says\r\n  and a second line\r\n"),
        "{moved:?}"
    );
    assert!(!plan.index.contains("a second line"));
    assert_eq!(
        plan.index.matches('\n').count(),
        plan.index.matches("\r\n").count()
    );
}

#[test]
fn a_last_line_with_no_newline_is_not_joined_to_the_next() {
    let (index, mut memories) = feedback(170);
    memories.add("oldest.md", Some(Group::Feedback), Some(date(2020, 1, 1)));
    memories.add("older.md", Some(Group::Project), Some(date(2020, 1, 2)));
    let index = format!("{index}- [oldest](oldest.md): last");
    let plan = plan(&index, &BrainFiles::new(), &memories.of()).unwrap();
    let moved = plan.files[&Group::Feedback].clone().unwrap();
    assert!(
        moved.contains("- [oldest](oldest.md): last\n- [feedback_000]"),
        "{moved:?}"
    );
}

#[test]
fn each_kind_has_its_own_file_and_pointer() {
    let (mut index, mut memories) = feedback(170);
    memories.add("project_a.md", Some(Group::Project), Some(date(2020, 1, 1)));
    memories.add("ref_a.md", Some(Group::Reference), Some(date(2020, 1, 1)));
    index.push_str(&line("project_a"));
    index.push_str(&line("ref_a"));
    let plan = plan(&index, &BrainFiles::new(), &memories.of()).unwrap();
    for (group, name) in [
        (Group::Feedback, "_brain_feedback.md"),
        (Group::Project, "_brain_project.md"),
        (Group::Reference, "_brain_reference.md"),
    ] {
        assert!(plan.files[&group].is_some());
        assert_eq!(plan.index.matches(&format!("({name})")).count(), 1);
    }
    assert!(lines(&plan.index) <= 135);
}

#[test]
fn a_file_of_brains_name_that_brain_did_not_make_is_left_and_its_kind_stays() {
    let (mut index, mut memories) = feedback(170);
    memories.add("project_a.md", Some(Group::Project), Some(date(2020, 1, 1)));
    index.push_str(&line("project_a"));
    let files = BrainFiles::from([(Group::Feedback, "my own notes\n".to_string())]);
    let plan = plan(&index, &files, &memories.of()).unwrap();
    assert!(!plan.files.contains_key(&Group::Feedback));
    assert!(plan.files[&Group::Project].is_some());
    assert!(plan.over);
    assert!(plan.index.contains("(feedback_000.md)"));
}

#[test]
fn a_rewritten_and_a_deleted_memory_leave_brains_file() {
    let (index, mut memories) = feedback(190);
    let first = plan(&index, &BrainFiles::new(), &memories.of()).unwrap();
    let files = apply(&BrainFiles::new(), &first.files);
    // A session rewrote one memory and wrote its line again; another memory was deleted.
    memories.add(
        "feedback_000.md",
        Some(Group::Feedback),
        Some(date(2026, 12, 6)),
    );
    memories.0.remove("feedback_001.md");
    let index = format!("{}- [again](feedback_000.md): reworded\n", first.index);
    let next = plan(&index, &files, &memories.of()).unwrap();
    assert_eq!(next.dropped, 2);
    let files = apply(&files, &next.files);
    let moved = &files[&Group::Feedback];
    assert!(!moved.contains("(feedback_000.md)") && !moved.contains("(feedback_001.md)"));
    assert!(next.index.contains("reworded"));
}

#[test]
fn a_pass_cut_before_the_index_was_written_resolves() {
    let (index, memories) = feedback(190);
    let first = plan(&index, &BrainFiles::new(), &memories.of()).unwrap();
    // brain's file was written, the index was not.
    let files = apply(&BrainFiles::new(), &first.files);
    let again = plan(&index, &files, &memories.of()).unwrap();
    assert_eq!(again.index, first.index);
    assert_eq!(
        apply(&files, &again.files),
        apply(&BrainFiles::new(), &first.files)
    );
}

#[test]
fn an_empty_brain_file_goes_with_its_pointer() {
    let (index, mut memories) = feedback(190);
    let first = plan(&index, &BrainFiles::new(), &memories.of()).unwrap();
    let files = apply(&BrainFiles::new(), &first.files);
    memories.0.clear();
    let next = plan(&first.index, &files, &memories.of()).unwrap();
    assert_eq!(next.files[&Group::Feedback], None);
    assert!(!next.index.contains("_brain_"));
}

#[test]
fn undo_puts_every_entry_back_and_takes_brains_files_away() {
    let (index, memories) = feedback(190);
    let first = plan(&index, &BrainFiles::new(), &memories.of()).unwrap();
    let files = apply(&BrainFiles::new(), &first.files);
    let back = undo(&first.index, &files).unwrap();
    assert_eq!(back.files[&Group::Feedback], None);
    assert!(!back.index.contains("_brain_"));
    assert_eq!(counted([back.index.as_str()]), counted([index.as_str()]));
}

#[test]
fn undo_leaves_the_newer_line_the_index_already_has() {
    let (index, memories) = feedback(190);
    let first = plan(&index, &BrainFiles::new(), &memories.of()).unwrap();
    let files = apply(&BrainFiles::new(), &first.files);
    let index = format!("{}- [again](feedback_000.md): reworded\n", first.index);
    let back = undo(&index, &files).unwrap();
    assert_eq!(back.index.matches("(feedback_000.md)").count(), 1);
}
