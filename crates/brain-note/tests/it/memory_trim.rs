use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};

use brain_note::memory_trim::{
    BrainFiles, Facts, Group, MOST_BYTES, MOST_LINES, is_memory, not_ours, plan, undo,
};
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
    memories.add(
        "_index_project.md",
        Some(Group::Project),
        Some(date(2020, 1, 1)),
    );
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
    let (mut index, mut memories) = feedback(130);
    for i in 0..45 {
        let name = format!("project_{i:03}");
        memories.add(&format!("{name}.md"), Some(Group::Project), None);
        index.push_str(&line(&name));
    }
    let files = BrainFiles::from([(Group::Feedback, "my own notes\n".to_string())]);
    let plan = plan(&index, &files, &memories.of()).unwrap();
    assert!(!plan.files.contains_key(&Group::Feedback));
    assert!(plan.files[&Group::Project].is_some());
    assert!(!plan.over);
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

#[test]
fn no_memory_is_read_for_an_index_under_the_trigger() {
    let (index, memories) = feedback(MOST_LINES);
    let (of, read) = (memories.of(), Cell::new(0));
    let counting = |name: &str| {
        read.set(read.get() + 1);
        of(name)
    };
    assert_eq!(plan(&index, &BrainFiles::new(), &counting), None);
    assert_eq!(read.get(), 0);
}

#[test]
fn a_memory_listed_twice_never_moves() {
    let (mut index, mut memories) = feedback(155);
    // With no day of their own, entries leave in index order: the second line would go last.
    memories.0.values_mut().for_each(|f| f.day = None);
    index.push_str("- [again](feedback_000.md): the part about tests\n");
    let first = plan(&index, &BrainFiles::new(), &memories.of()).unwrap();
    assert!(first.index.contains(&line("feedback_000")));
    assert!(first.index.contains("the part about tests"));
    let files = apply(&BrainFiles::new(), &first.files);
    assert_eq!(plan(&first.index, &files, &memories.of()), None);
}

/// An index of `stay` entries that may not move, then `n` feedback entries.
fn held_back(stay: usize, n: usize) -> (String, Memories) {
    let (moving, mut memories) = feedback(n);
    let mut index = String::new();
    for i in 0..stay {
        let name = format!("user_{i:03}");
        memories.add(&format!("{name}.md"), None, None);
        index.push_str(&line(&name));
    }
    (index + &moving, memories)
}

#[test]
fn targets_out_of_reach_take_no_more_than_gets_under_the_trigger() {
    let (index, memories) = held_back(150, 20);
    let plan = plan(&index, &BrainFiles::new(), &memories.of()).unwrap();
    // 170 lines and a pointer: 16 leave for 155, and 4 stay loaded.
    assert_eq!(plan.moved, 16);
    assert_eq!(lines(&plan.index), 155);
    assert!(!plan.over);
    assert!(plan.index.contains("(feedback_016.md)"));
}

#[test]
fn a_trigger_out_of_reach_leaves_an_index_that_still_loads() {
    for moving in [1, 10, 39] {
        let (index, memories) = held_back(160, moving);
        assert_eq!(plan(&index, &BrainFiles::new(), &memories.of()), None);
    }
}

#[test]
fn bytes_at_the_reminder_are_not_under_it() {
    let (moving, memories) = feedback(150);
    let long = |pad: usize| {
        let index = format!("{}\n{moving}", "x".repeat(pad));
        plan(&index, &BrainFiles::new(), &memories.of())
            .unwrap()
            .index
            .len()
    };
    // Padded so that the same move would end on 20,000 exactly.
    let after = long(19_100 + 20_000 - long(19_100));
    assert!(after < 20_000, "{after}");
}

#[test]
fn bytes_out_of_reach_of_loading_come_as_low_as_all_out_brings_them() {
    let (moving, memories) = feedback(20);
    let index = format!("{}\n{moving}", "x".repeat(25_100));
    let plan = plan(&index, &BrainFiles::new(), &memories.of()).unwrap();
    assert_eq!(plan.moved, 20);
}

#[test]
fn bytes_that_load_are_not_pushed_past_loading_for_the_lines() {
    let mut memories = Memories::default();
    for name in ["a.md", "b.md"] {
        memories.add(name, Some(Group::Feedback), None);
    }
    // 201 lines and 24,940 bytes, and two entries shorter together than a pointer.
    let prose = "p\n".repeat(198);
    let entries = "- [a](a.md)\n- [b](b.md)\n";
    let pad = "x".repeat(24_940 - prose.len() - entries.len() - 1);
    let index = format!("{prose}{pad}\n{entries}");
    assert_eq!((lines(&index), index.len()), (201, 24_940));
    assert_eq!(plan(&index, &BrainFiles::new(), &memories.of()), None);
}

#[test]
fn a_trigger_out_of_reach_moves_until_claude_code_stops_asking() {
    let (index, memories) = held_back(156, 44);
    let plan = plan(&index, &BrainFiles::new(), &memories.of()).unwrap();
    // 200 lines and a pointer: 42 leave for 159.
    assert_eq!((plan.moved, lines(&plan.index)), (42, 159));
}

#[test]
fn bytes_out_of_reach_of_the_trigger_move_until_claude_code_stops_asking() {
    let (moving, memories) = feedback(150);
    let index = format!("{}\n{moving}", "x".repeat(19_100));
    let plan = plan(&index, &BrainFiles::new(), &memories.of()).unwrap();
    assert!(
        (19_900..20_000).contains(&plan.index.len()),
        "{}",
        plan.index.len()
    );
    assert!(plan.moved < 150);
}

#[test]
fn a_trigger_out_of_reach_moves_until_the_index_loads() {
    let (index, memories) = held_back(160, 45);
    let plan = plan(&index, &BrainFiles::new(), &memories.of()).unwrap();
    // 205 lines and a pointer: 6 leave for the 200 a session loads.
    assert_eq!((plan.moved, lines(&plan.index)), (6, 200));
    assert!(plan.over);
}

#[test]
fn a_trigger_out_of_reach_moves_until_the_bytes_load() {
    let (moving, memories) = feedback(20);
    let index = format!("{}\n{moving}", "x".repeat(24_500));
    let plan = plan(&index, &BrainFiles::new(), &memories.of()).unwrap();
    assert!(
        (24_900..=25_000).contains(&plan.index.len()),
        "{}",
        plan.index.len()
    );
    assert!(plan.moved < 20);
}

#[test]
fn a_load_limit_out_of_reach_takes_all_that_may_move() {
    let (index, memories) = held_back(205, 10);
    let plan = plan(&index, &BrainFiles::new(), &memories.of()).unwrap();
    assert_eq!((plan.moved, lines(&plan.index)), (10, 206));
}

#[test]
fn a_move_that_brings_neither_lines_nor_bytes_nearer_loading_is_not_made() {
    // One line out and a longer pointer in.
    let (index, memories) = held_back(205, 1);
    assert_eq!(plan(&index, &BrainFiles::new(), &memories.of()), None);
    // Only the lines are over what loads, and one long line out makes them no fewer.
    let (mut index, memories) = held_back(205, 1);
    index = index.replace("what feedback_000 says", &"long ".repeat(80));
    assert_eq!(plan(&index, &BrainFiles::new(), &memories.of()), None);
    // Only the bytes are over, and a pointer is longer than the two lines it would stand for.
    let (moving, memories) = feedback(2);
    let index = format!("{}\n{moving}", "x".repeat(25_100));
    assert_eq!(plan(&index, &BrainFiles::new(), &memories.of()), None);
}

#[test]
fn the_newest_entry_stays_where_a_pointer_of_its_own_gains_nothing() {
    let (mut index, mut memories) = held_back(205, 5);
    memories.add("project_a.md", Some(Group::Project), None);
    index.push_str(&line("project_a"));
    let plan = plan(&index, &BrainFiles::new(), &memories.of()).unwrap();
    assert_eq!((plan.moved, lines(&plan.index)), (5, 207));
    assert!(plan.index.contains("(project_a.md)"));
}

#[test]
fn a_fence_closes_only_on_its_own_mark() {
    let (index, mut memories) = feedback(170);
    for name in ["tilde", "short", "worded", "after"] {
        let name = format!("{name}.md");
        memories.add(&name, Some(Group::Feedback), Some(date(2020, 1, 1)));
    }
    let stay = [
        "```\n~~~\n- [tilde](tilde.md): another mark\n~~~\n```\n",
        "````\n```\n- [short](short.md): a shorter run\n```\n````\n",
        "~~~\n~~~text\n- [worded](worded.md): words after the mark\n~~~\n",
    ];
    // A longer run with only spaces after it closes, and neither a heading nor inline code opens
    // another, so the entry under them is one.
    let after = "```\ncode\n````  \n### rules\n`code` is no fence\n- [after](after.md): past\n";
    let index = format!("{}{after}{index}", stay.concat());
    let plan = plan(&index, &BrainFiles::new(), &memories.of()).unwrap();
    for kept in stay {
        assert!(plan.index.contains(kept), "{kept}");
    }
    assert!(!plan.index.contains("(after.md)"));
}

#[test]
fn inline_code_in_three_backticks_opens_no_fence() {
    let (index, memories) = feedback(200);
    for above in [
        "```cargo test``` runs the suite\n",
        "```a``` first\n```b``` second\n",
    ] {
        let index = format!("{above}{index}");
        let plan = plan(&index, &BrainFiles::new(), &memories.of());
        assert!(plan.is_some_and(|p| p.moved > 0), "{above}");
    }
}

#[test]
fn a_comment_closed_on_its_line_hides_nothing() {
    let (index, memories) = feedback(200);
    let index = format!("<!-- done -->\n{index}");
    let plan = plan(&index, &BrainFiles::new(), &memories.of());
    assert!(plan.is_some_and(|p| p.moved > 0));
}

#[test]
fn a_line_that_closes_a_comment_and_opens_another_leaves_it_open() {
    let (index, mut memories) = feedback(200);
    memories.add("hidden.md", Some(Group::Feedback), Some(date(2020, 1, 1)));
    let hidden = format!("<!--\nfirst\n--> and <!--\n{}-->\n", line("hidden"));
    let index = format!("{hidden}{index}");
    let plan = plan(&index, &BrainFiles::new(), &memories.of()).unwrap();
    assert!(plan.index.contains(&hidden));
}

#[test]
fn an_entry_that_leaves_a_comment_or_a_fence_open_stays() {
    let (index, mut memories) = feedback(170);
    for name in ["comment", "fence", "closed", "b"] {
        let name = format!("{name}.md");
        memories.add(&name, Some(Group::Feedback), Some(date(2020, 1, 1)));
    }
    let stay = [
        "- [comment](comment.md): x\n  <!-- see below\n- [b](b.md): y\n-->\n",
        "- [fence](fence.md): x\n  ```\n- [b](b.md): y\n```\n",
    ];
    // One opened and closed under its own entry leaves with it.
    let closed = "- [closed](closed.md): x\n  <!--\n  aside\n  -->\n";
    let index = format!("{}{closed}{index}", stay.concat());
    let plan = plan(&index, &BrainFiles::new(), &memories.of()).unwrap();
    for kept in stay {
        assert!(plan.index.contains(kept), "{kept}");
    }
    assert!(
        plan.files[&Group::Feedback]
            .as_ref()
            .unwrap()
            .contains(closed)
    );
}

#[test]
fn undo_keeps_the_pointer_to_a_file_it_does_not_take_back() {
    let (mut index, mut memories) = feedback(170);
    memories.add("project_a.md", Some(Group::Project), Some(date(2020, 1, 1)));
    index.push_str(&line("project_a"));
    let first = plan(&index, &BrainFiles::new(), &memories.of()).unwrap();
    let mut files = apply(&BrainFiles::new(), &first.files);
    let edited = files[&Group::Feedback].replacen('#', "# My", 1);
    files.insert(Group::Feedback, edited);
    let back = undo(&first.index, &files).unwrap();
    assert!(back.index.contains("(_brain_feedback.md)"));
    assert!(!back.index.contains("(_brain_project.md)"));
    assert!(!back.files.contains_key(&Group::Feedback));
    assert_eq!(back.files[&Group::Project], None);
    assert_eq!(not_ours(&files).collect::<Vec<_>>(), [Group::Feedback]);
}

#[test]
fn a_memorys_name_is_markdown_but_not_the_index_a_hidden_file_or_one_set_aside() {
    assert!(is_memory("feedback_a.md"));
    for name in ["MEMORY.md", "_index_project.md", ".hidden.md", "notes.txt"] {
        assert!(!is_memory(name), "{name}");
    }
}

#[test]
fn undo_takes_out_a_pointer_whose_file_is_gone() {
    let (index, memories) = feedback(190);
    let first = plan(&index, &BrainFiles::new(), &memories.of()).unwrap();
    let back = undo(&first.index, &BrainFiles::new()).unwrap();
    assert!(!back.index.contains("_brain_"));
}
