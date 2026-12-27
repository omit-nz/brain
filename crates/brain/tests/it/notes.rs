//! Listing notes by date or folder, by command and by tool.

use std::fs;

use serde_json::{Value, json};

use crate::Home;
use crate::mcp::{Mcp, indexed};

const MORE: &str = "More not listed: narrow the dates or folder, or raise the limit.";

/// The tool's own, with the limit that only it has.
const MORE_BY_THE_TOOL: &str =
    "More not listed: narrow the dates or folder, or raise the limit (the tool names at most 100).";

const BY_DAY: &str =
    "Notes that state no day, or only a day still to come, are not in a list by date.";

fn note(day: &str, body: &str) -> String {
    format!("---\ndate: {day}\n---\n{body}\n")
}

/// Notes of three days in three folders, one folder's name a prefix of another's.
fn kept() -> Home {
    let notes = [
        ("kiln.md", note("2026-11-30", "# Kiln log")),
        ("studio/glaze.md", note("2026-12-02", "# Glaze mix")),
        ("studio/clay.md", note("2026-12-15", "# Clay order")),
        ("studio-old/wheel.md", note("2026-12-09", "# Wheel")),
    ];
    let refs: Vec<(&str, &str)> = notes.iter().map(|(p, t)| (*p, t.as_str())).collect();
    indexed(&refs)
}

/// The paths `brain notes <args>` lists, in order.
fn listed(h: &Home, args: &[&str]) -> Vec<String> {
    let all: Vec<&str> = ["notes"].iter().chain(args).copied().collect();
    h.run(&all)
        .lines()
        .filter_map(|line| line.split("  ").nth(2))
        .map(String::from)
        .collect()
}

fn tool(h: &Home, args: Value) -> (String, bool) {
    asked(&mut Mcp::start(h), args)
}

/// The tool's reply without the line that opens it while no daemon runs, as none does here.
fn asked(m: &mut Mcp, args: Value) -> (String, bool) {
    let (said, err) = m.text("list_notes", args);
    let said = match said.split_once('\n') {
        Some((notice, rest))
            if notice.starts_with("brain's background updating is not running") =>
        {
            rest.to_owned()
        }
        _ => said,
    };
    (said, err)
}

/// What `brain notes <args>` prints to the person at their terminal.
fn seen(h: &Home, args: &[&str]) -> String {
    let mut brain = h.brain();
    brain
        .env("BRAIN_TEST_TERMINAL", "1")
        .arg("notes")
        .args(args);
    let out = brain.output().unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap()
}

fn refused(h: &Home, args: &[&str]) -> String {
    let out = h.brain().arg("notes").args(args).output().unwrap();
    assert!(!out.status.success(), "{args:?} was not refused");
    String::from_utf8(out.stderr).unwrap()
}

#[test]
fn notes_are_listed_newest_first_with_their_day_id_path_and_title() {
    let h = kept();
    assert_eq!(
        listed(&h, &[]),
        [
            "studio/clay.md",
            "studio-old/wheel.md",
            "studio/glaze.md",
            "kiln.md"
        ]
    );
    let said = h.run(&["notes"]);
    let first: Vec<&str> = said.lines().next().unwrap().split("  ").collect();
    assert_eq!(first[0], "2026-12-15", "{said}");
    assert!(uuid::Uuid::parse_str(first[1]).is_ok(), "{said}");
    assert_eq!(first[3], "Clay order", "{said}");
}

#[test]
fn from_leaves_out_the_days_before_it() {
    let h = kept();
    assert_eq!(
        listed(&h, &["--from", "2026-12-09"]),
        ["studio/clay.md", "studio-old/wheel.md"]
    );
}

#[test]
fn to_leaves_out_the_days_after_it() {
    let h = kept();
    assert_eq!(
        listed(&h, &["--to", "2026-12-02"]),
        ["studio/glaze.md", "kiln.md"]
    );
}

#[test]
fn a_month_is_its_first_day_to_its_last() {
    let h = indexed(&[
        ("before.md", &note("2026-11-30", "x")),
        ("first.md", &note("2026-12-01", "x")),
        ("last.md", &note("2026-12-31", "x")),
        ("after.md", &note("2027-01-01", "x")),
    ]);
    assert_eq!(
        listed(&h, &["--month", "2026-11", "--now", "2027-02-01T00:00:00Z"]),
        ["before.md"]
    );
    assert_eq!(
        listed(&h, &["--month", "2026-12", "--now", "2027-02-01T00:00:00Z"]),
        ["last.md", "first.md"]
    );
}

#[test]
fn a_folder_holds_what_is_under_it_and_not_what_only_starts_with_its_name() {
    let h = kept();
    for folder in ["studio", "studio/"] {
        assert_eq!(
            listed(&h, &["--folder", folder]),
            ["studio/clay.md", "studio/glaze.md"]
        );
    }
    assert_eq!(listed(&h, &["--folder", "."]).len(), 4);
}

#[test]
fn a_limit_says_that_it_left_some_out() {
    let h = kept();
    let said = h.run(&["notes", "--limit", "3"]);
    assert_eq!(said.lines().count(), 4, "{said}");
    assert_eq!(said.lines().last().unwrap(), MORE);
    assert!(!h.run(&["notes", "--limit", "4"]).contains(MORE));
}

#[test]
fn a_date_that_is_none_is_refused() {
    let h = kept();
    for args in [
        ["--from", "2026-13-01"],
        ["--to", "december"],
        ["--month", "2026-13"],
        ["--month", "2026-12-01"],
        ["--from", "2026-12-01T10:00"],
        ["--to", "20261201"],
    ] {
        let why = refused(&h, &args);
        assert!(why.contains(args[1]), "{args:?}: {why}");
    }
}

#[test]
fn a_last_day_before_the_first_is_refused() {
    let why = refused(&kept(), &["--from", "2026-12-09", "--to", "2026-12-01"]);
    assert!(why.contains("is before"), "{why}");
}

#[test]
fn a_month_and_a_day_are_refused_together() {
    let why = refused(&kept(), &["--month", "2026-12", "--from", "2026-12-01"]);
    assert!(why.contains("month"), "{why}");
}

#[test]
fn a_folder_with_no_indexed_note_is_refused() {
    let h = kept();
    for folder in [
        "garden",
        "stud",
        "../studio",
        "kiln.md",
        "/",
        "/studio",
        "",
        "\\",
        "\\\\",
        "\\\\?\\",
        "\\\\?\\studio",
        "\\studio",
    ] {
        let why = refused(&h, &["--folder", folder]);
        assert!(why.contains("no folder"), "{folder}: {why}");
        let (said, err) = tool(&h, json!({"folder": folder}));
        assert!(err && said.contains("no folder"), "{folder}: {said}");
    }
}

#[test]
fn a_folder_with_an_empty_name_is_refused_in_plain_words() {
    let h = kept();
    let plain = "no folder with an empty name holds a note brain can list";
    for folder in ["", "  "] {
        let why = refused(&h, &["--folder", folder]);
        assert!(why.contains(plain), "{folder:?}: {why}");
        let (said, _) = tool(&h, json!({"folder": folder}));
        assert_eq!(said, plain, "{folder:?}");
    }
}

#[test]
fn the_commands_help_speaks_to_the_person_and_names_no_limit_of_the_tool() {
    let help = Home::new().run(&["notes", "--help"]);
    assert!(help.contains("under this folder of your notes"), "{help}");
    assert!(!help.contains("their notes"), "{help}");
    assert!(!help.contains("the tool"), "{help}");
}

#[test]
fn a_note_tagged_no_ai_is_never_listed() {
    let h = indexed(&[
        (
            "tagged.md",
            "---\ndate: 2026-12-03\ntags: [no-ai]\n---\n# Tagged\n",
        ),
        (
            "commented.md",
            "---\ndate: 2026-12-03\ntags: #no-ai\n---\n# Commented\n",
        ),
        (
            "inline.md",
            "---\ndate: 2026-12-03\n---\n# Inline\n\nkeep #no-ai\n",
        ),
        ("open.md", &note("2026-12-01", "# Open")),
    ]);
    assert_eq!(listed(&h, &["--limit", "1"]), ["open.md"]);
    let (said, err) = tool(&h, json!({}));
    assert!(!err, "{said}");
    assert!(said.contains("path=\"open.md\""), "{said}");
    for kept in ["tagged", "commented", "inline", "Inline"] {
        assert!(!said.contains(kept), "{said}");
    }
}

#[test]
fn a_note_tagged_since_the_index_is_not_listed() {
    let h = kept();
    h.put("kiln.md", &note("2026-11-30", "# Kiln log\n\n#no-ai"));
    assert!(!listed(&h, &[]).contains(&"kiln.md".to_string()));
}

/// The index still holds the tagged note's title, day and id for the path the new file took.
#[test]
fn a_new_file_at_a_tagged_notes_path_does_not_name_the_tagged_note() {
    let h = indexed(&[
        ("a.md", "---\ntags: [no-ai]\n---\n# Quince ledger\n"),
        ("open.md", &note("2026-12-01", "# Open")),
    ]);
    h.put("a.md", "# Shopping\n");
    let (said, err) = tool(&h, json!({}));
    assert!(!err, "{said}");
    assert!(!said.contains("Quince"), "{said}");
    assert_eq!(said.lines().count(), 1, "{said}");
    assert_eq!(listed(&h, &[]), ["open.md"]);
    h.run(&["index"]);
    let said = h.run(&["notes"]);
    assert!(said.contains("a.md  Shopping"), "{said}");
    assert!(!said.contains("Quince"), "{said}");
}

#[test]
fn the_list_is_of_the_index_and_holds_no_room_post() {
    let h = indexed(&[
        ("kiln.md", &note("2026-12-01", "# Kiln log")),
        ("gone.md", &note("2026-12-02", "# Gone")),
        (
            "rooms/squads/20261201T080000Z-p.md",
            "---\nauthor: lane\ntitle: post\nposted: 2026-12-01T08:00:00Z\n---\nbody\n",
        ),
    ]);
    fs::remove_file(h.vault.path().join("gone.md")).unwrap();
    h.put("unindexed.md", &note("2026-12-03", "# Not yet read"));
    assert_eq!(listed(&h, &[]), ["kiln.md"]);
}

/// A folder of the person's own, on a disk that tells the two apart or not.
#[test]
fn a_folder_called_rooms_with_a_capital_is_listed() {
    let h = indexed(&[("Rooms/kitchen.md", &note("2026-12-01", "# Kitchen"))]);
    assert_eq!(listed(&h, &[]), ["Rooms/kitchen.md"]);
    assert_eq!(listed(&h, &["--folder", "Rooms"]), ["Rooms/kitchen.md"]);
}

#[test]
fn a_note_one_folder_down_in_a_folder_called_rooms_is_listed() {
    let h = indexed(&[
        ("Rooms/kitchen/plan.md", &note("2026-12-01", "# Plan")),
        // A time alone is no post's name.
        (
            "Rooms/kitchen/20261201T080000Z.md",
            &note("2026-10-01", "# Timed"),
        ),
    ]);
    assert_eq!(
        listed(&h, &["--folder", "Rooms"]),
        ["Rooms/kitchen/plan.md", "Rooms/kitchen/20261201T080000Z.md"]
    );
}

#[test]
fn a_note_one_folder_down_in_a_folder_called_rooms_marks_the_one_it_supersedes() {
    let h = indexed(&[
        ("old.md", &note("2026-11-01", "# Old")),
        (
            "Rooms/kitchen/plan.md",
            "---\ndate: 2026-12-01\nsupersedes: old\n---\n# Plan\n",
        ),
    ]);
    let (said, _) = tool(&h, json!({}));
    let old = line_of(&said, "old.md");
    let mark = " overtaken_by=\"Rooms/kitchen/plan.md\" />";
    assert!(old.ends_with(mark), "{said}");
}

/// Where a disk that ignores case puts brain's posts when the person has a `Rooms` folder.
#[test]
fn a_post_under_a_folder_called_rooms_with_a_capital_is_not_listed() {
    let post = "---\nauthor: lane\ntitle: post\nposted: 2026-12-01T08:00:00Z\n---\nbody\n";
    let h = indexed(&[
        ("Rooms/kitchen.md", &note("2026-12-01", "# Kitchen")),
        ("Rooms/squads/20261201T080000Z-p.md", post),
    ]);
    assert_eq!(listed(&h, &[]), ["Rooms/kitchen.md"]);
    assert_eq!(listed(&h, &["--folder", "Rooms"]), ["Rooms/kitchen.md"]);
}

#[test]
fn a_note_that_states_no_day_shows_when_brain_first_saw_it() {
    let h = indexed(&[
        ("undated.md", "# Undated\n"),
        ("dated.md", &note("2026-01-01", "# Dated")),
    ]);
    let said = h.run(&["notes"]);
    let last = said.lines().last().unwrap();
    assert!(last.starts_with("first seen 2"), "{said}");
    assert!(last.ends_with("undated.md  Undated"), "{said}");
    assert_eq!(listed(&h, &["--from", "2000-01-01"]), ["dated.md"]);
}

#[test]
fn a_list_by_day_says_that_notes_with_no_day_are_not_in_it() {
    let h = indexed(&[
        ("Meeting notes.md", "What we said\n"),
        ("ahead.md", &note("2026-12-20", "# Ahead")),
        ("dated.md", &note("2026-12-01", "# Dated")),
    ]);
    let now = ["--now", "2026-12-10T00:00:00Z"];
    for days in [
        ["--month", "2026-12"],
        ["--from", "2026-12-01"],
        ["--to", "2026-12-31"],
    ] {
        let args: Vec<&str> = ["notes"].iter().chain(&days).chain(&now).copied().collect();
        let said = h.run(&args);
        assert_eq!(said.lines().count(), 2, "{said}");
        assert!(said.contains("dated.md"), "{said}");
        assert_eq!(said.lines().last(), Some(BY_DAY), "{said}");
    }
    let (said, _) = tool(&h, json!({"month": "2026-12"}));
    assert_eq!(said.lines().last(), Some(BY_DAY), "{said}");
    assert!(!h.run(&["notes"]).contains(BY_DAY));
    let (said, _) = tool(&h, json!({}));
    assert!(!said.contains(BY_DAY), "{said}");
}

/// Said before the call too, so the model does not read a list by day as every note.
#[test]
fn the_tool_and_its_days_say_that_notes_with_no_day_are_left_out() {
    let h = indexed(&[]);
    let r = Mcp::start(&h).request("tools/list", json!({}));
    let tools = r["result"]["tools"].as_array().unwrap();
    let tool = tools.iter().find(|t| t["name"] == "list_notes").unwrap();
    let fields = &tool["inputSchema"]["properties"];
    for said in [
        &tool["description"],
        &fields["from"]["description"],
        &fields["to"]["description"],
        &fields["month"]["description"],
    ] {
        let said = said.as_str().unwrap().replace('\n', " ");
        assert!(said.contains("state no day"), "{said}");
    }
}

#[test]
fn undated_notes_are_listed_newest_first_seen_first() {
    let h = Home::new();
    h.init();
    h.put("a-early.md", "# Early\n");
    h.run(&["--now", "2026-11-01T00:00:00Z", "index"]);
    h.put("z-late.md", "# Late\n");
    h.run(&["--now", "2026-12-01T00:00:00Z", "index"]);
    let said = h.run(&["notes"]);
    assert_eq!(listed(&h, &[]), ["z-late.md", "a-early.md"], "{said}");
    assert!(said.starts_with("first seen 2026-12-01"), "{said}");
}

#[test]
fn a_dated_note_comes_before_undated_ones_listed_newest_first_seen_first() {
    let h = Home::new();
    h.init();
    h.put("a-early.md", "# Early\n");
    h.run(&["--now", "2026-11-01T00:00:00Z", "index"]);
    h.put("m-dated.md", &note("2026-10-01", "# Dated"));
    h.put("z-late.md", "# Late\n");
    h.run(&["--now", "2026-12-01T00:00:00Z", "index"]);
    assert_eq!(
        listed(&h, &[]),
        ["m-dated.md", "z-late.md", "a-early.md"],
        "{}",
        h.run(&["notes"])
    );
}

#[test]
fn notes_of_one_said_day_or_one_first_seen_day_list_by_path() {
    let h = Home::new();
    h.init();
    // The index takes a pass's files in path order, so the later path of each pair goes in
    // first: only the path tie-break can then put the pair in path order.
    h.put("b-said.md", &note("2026-11-15", "# B"));
    h.put("y-unsaid.md", "# Y\n");
    h.run(&["--now", "2026-12-01T00:00:00Z", "index"]);
    h.put("a-said.md", &note("2026-11-15", "# A"));
    h.put("x-unsaid.md", "# X\n");
    h.run(&["--now", "2026-12-01T00:00:00Z", "index"]);
    // First seen a day later than the other two, which orders no note that says its own day.
    h.put("c-said.md", &note("2026-11-15", "# C"));
    h.run(&["--now", "2026-12-02T00:00:00Z", "index"]);
    assert_eq!(
        listed(&h, &[]),
        [
            "a-said.md",
            "b-said.md",
            "c-said.md",
            "x-unsaid.md",
            "y-unsaid.md"
        ],
        "{}",
        h.run(&["notes"])
    );
}

#[test]
fn the_tool_takes_the_same_filters_and_gives_the_same_notes() {
    let h = kept();
    let (said, err) = tool(
        &h,
        json!({"month": "2026-12", "folder": "studio", "limit": 1}),
    );
    assert!(!err, "{said}");
    let lines: Vec<&str> = said.lines().collect();
    assert_eq!(lines.len(), 3, "{said}");
    assert!(lines[0].starts_with("<note id=\""), "{said}");
    assert!(
        lines[0].ends_with("path=\"studio/clay.md\" title=\"Clay order\" said=\"2026-12-15\" />"),
        "{said}"
    );
    assert_eq!(lines[1], MORE_BY_THE_TOOL);
    let (said, _) = tool(&h, json!({"from": "2026-12-02", "to": "2026-12-09"}));
    assert!(said.contains("studio/glaze.md"), "{said}");
    assert!(said.contains("studio-old/wheel.md"), "{said}");
    assert!(!said.contains("clay.md"), "{said}");
}

/// The line of the tool's reply that lists `path`.
fn line_of<'a>(said: &'a str, path: &str) -> &'a str {
    let path = format!(" path=\"{path}\"");
    said.lines().find(|l| l.contains(&path)).expect(said)
}

#[test]
fn the_tool_marks_a_note_another_supersedes_and_not_the_other() {
    let h = indexed(&[
        ("old.md", "point the quince at the copy\n"),
        ("r&d.md", "---\nsupersedes: old\n---\nlater\n"),
    ]);
    let (said, _) = tool(&h, json!({}));
    let old = line_of(&said, "old.md");
    assert!(old.ends_with(" overtaken_by=\"r&amp;d.md\" />"), "{said}");
    let new = line_of(&said, "r&amp;d.md");
    assert!(!new.contains("overtaken_by"), "{said}");
    // The mark stands when the note that overtakes is itself outside what was asked for.
    let (said, _) = tool(&h, json!({"limit": 1}));
    assert!(said.contains("overtaken_by=\"r&amp;d.md\""), "{said}");
}

/// Windows takes no escape in a file name.
#[cfg(unix)]
#[test]
fn an_escape_a_path_leaves_open_does_not_eat_the_title() {
    let h = indexed(&[("kiln\u{1b}]0;.md", "# Ledger\n")]);
    let said = h.run(&["notes"]);
    assert!(said.ends_with("  kiln  Ledger\n"), "{said:?}");
}

#[test]
fn an_escape_a_title_leaves_open_does_not_eat_the_mark() {
    let h = indexed(&[
        ("old.md", "# Old \u{1b}]0;ledger\n"),
        ("later.md", "---\nsupersedes: old\n---\nlater\n"),
    ]);
    let said = h.run(&["notes"]);
    assert!(said.contains("\n    overtaken by later.md\n"), "{said}");
    assert!(!said.contains('\u{1b}'), "{said}");
}

/// The note that `old.md` is overtaken by, as the tool marks it, once `change` is made to it.
fn mark_after(later: &str, change: impl FnOnce(&Home)) -> Option<String> {
    let h = indexed(&[("old.md", "# Old\n"), ("later.md", later)]);
    change(&h);
    let (said, _) = tool(&h, json!({}));
    let (_, mark) = line_of(&said, "old.md").split_once(" overtaken_by=\"")?;
    Some(mark.trim_end_matches("\" />").to_owned())
}

const LATER: &str = "---\nsupersedes: old\n---\nlater\n";

#[test]
fn a_note_that_is_gone_marks_nothing() {
    assert_eq!(mark_after(LATER, |_| ()).as_deref(), Some("later.md"));
    let deleted = |h: &Home| fs::remove_file(h.vault.path().join("later.md")).unwrap();
    assert_eq!(mark_after(LATER, deleted), None);
}

#[cfg(unix)]
#[test]
fn a_note_swapped_for_a_link_marks_nothing() {
    let linked = |h: &Home| {
        let (at, away) = (
            h.vault.path().join("later.md"),
            h.home.path().join("away.md"),
        );
        fs::rename(&at, &away).unwrap();
        std::os::unix::fs::symlink(&away, &at).unwrap();
    };
    assert_eq!(mark_after(LATER, linked), None);
}

#[test]
fn a_tagged_note_that_supersedes_one_is_not_named_by_its_mark() {
    let h = indexed(&[
        ("old.md", "point the quince at the copy\n"),
        (
            "tagged.md",
            "---\nsupersedes: old\ntags: [no-ai]\n---\nlater\n",
        ),
    ]);
    let (said, _) = tool(&h, json!({}));
    assert!(said.contains("path=\"old.md\""), "{said}");
    assert!(!said.contains("tagged"), "{said}");
    assert!(!said.contains("overtaken_by"), "{said}");
}

#[test]
fn the_tool_refuses_what_the_command_refuses_and_says_when_none_match() {
    let h = kept();
    for args in [
        json!({"from": "yesterday"}),
        json!({"from": "2026-12-09", "to": "2026-12-01"}),
        json!({"folder": "garden"}),
    ] {
        let (said, err) = tool(&h, args.clone());
        assert!(err, "{args}: {said}");
    }
    let (said, err) = tool(&h, json!({"month": "2025-01"}));
    assert!(!err, "{said}");
    assert_eq!(said, format!("No note brain indexes matches.\n{BY_DAY}"));
    let (said, _) = tool(&h, json!({"limit": 0}));
    assert!(said.starts_with("<note "), "{said}");
    assert_eq!(
        h.run(&["notes", "--month", "2025-01"]),
        format!("No note brain indexes matches.\n{BY_DAY}\n")
    );
}

const TAGGED: &str = "---\ndate: 2026-11-05\ntags: [no-ai]\n---\n# Tagged\n";

#[cfg(unix)]
#[test]
fn a_floored_folder_is_refused_like_a_missing_one() {
    let h = Home::with_floors();
    h.init();
    h.put("open.md", &note("2026-12-01", "# Open"));
    h.put("retainers/fees.md", &note("2026-12-02", "# Fees"));
    h.put(
        "retainers/.brain-floor.toml",
        "id = \"0194f3a0-0000-7000-8000-000000000001\"\nmin_tier = \"commercial\"\n",
    );
    h.run(&["index"]);
    assert_eq!(listed(&h, &["--limit", "1"]), ["open.md"]);
    assert_eq!(h.run(&["notes", "--limit", "1"]).lines().count(), 1);
    assert!(refused(&h, &["--folder", "retainers"]).contains("no folder"));
    let (said, _) = tool(&h, json!({}));
    assert!(!said.contains("fees"), "{said}");
}

/// The tool's reply over `count` notes with file names `long` characters and more, asked for all.
fn all_of(count: usize, long: usize) -> String {
    let notes: Vec<(String, String)> = (0..count)
        .map(|i| {
            let name = format!("{}{i:03}.md", "n".repeat(long));
            (name, note("2026-12-01", "x"))
        })
        .collect();
    let refs: Vec<(&str, &str)> = notes.iter().map(|(p, t)| (&**p, &**t)).collect();
    let (said, err) = tool(&indexed(&refs), json!({"limit": 1000}));
    assert!(!err, "{said}");
    said
}

#[test]
fn the_tool_names_at_most_a_hundred_and_says_there_are_more() {
    let said = all_of(101, 1);
    assert_eq!(said.lines().count(), 101);
    assert!(said.ends_with(&format!("\n{MORE_BY_THE_TOOL}")), "{said}");
}

#[test]
fn what_the_tools_reply_has_no_room_for_is_said_to_be_left() {
    let said = all_of(100, 180);
    assert!(said.len() <= 32_000, "{}", said.len());
    let named = said.lines().filter(|l| l.starts_with("<note ")).count();
    assert!(named < 100, "{named}");
    assert_eq!(said.lines().last(), Some(MORE_BY_THE_TOOL));
}

#[test]
fn the_command_marks_an_overtaken_note_as_the_tool_does() {
    let h = indexed(&[
        ("old.md", "point the quince at the copy\n"),
        ("r&d.md", "---\nsupersedes: old\n---\nlater\n"),
    ]);
    let said = h.run(&["notes"]);
    let mut lines = said.lines();
    lines.find(|l| l.contains("  old.md  ")).expect(&said);
    assert_eq!(lines.next(), Some("    overtaken by r&d.md"), "{said}");
    assert_eq!(said.matches("overtaken by").count(), 1, "{said}");
    h.put(
        "r&d.md",
        "---\nsupersedes: old\ntags: [no-ai]\n---\nlater\n",
    );
    let said = h.run(&["notes"]);
    assert!(
        said.contains("old.md") && !said.contains("overtaken"),
        "{said}"
    );
}

/// Checks that a note of `text` is in no list a program is given and in the person's, and that a
/// program is told nothing of it.
fn is_held(text: &str) {
    let h = indexed(&[("note.md", text), ("open.md", "words\n")]);
    let (said, err) = tool(&h, json!({}));
    assert!(!err, "{said}");
    assert_eq!(said.lines().count(), 1, "the tool: {said}");
    assert!(said.contains("path=\"open.md\""), "the tool: {said}");
    let said = h.run(&["notes"]);
    assert_eq!(said.lines().count(), 1, "the command: {said}");
    assert!(said.contains("  open.md  "), "the command: {said}");
    let said = seen(&h, &[]);
    assert_eq!(said.lines().count(), 2, "the person: {said}");
    assert!(said.contains("  note.md  "), "the person: {said}");
}

#[test]
fn a_note_with_the_tag_in_a_frontmatter_comment_is_held() {
    is_held("---\ntitle: t\n# no-ai: client call\n---\nwords\n");
}

#[test]
fn a_note_with_the_tag_after_a_dash_is_held() {
    is_held("-#no-ai\n");
}

#[test]
fn a_note_with_the_tag_as_its_only_frontmatter_is_held() {
    is_held("---\ntags:no-ai\n---\nwords\n");
}

#[test]
fn a_note_with_the_tag_in_upper_case_is_held() {
    is_held("Kept back by its writer. #NO-AI\n");
}

/// The tag is read from the whole frontmatter, so doubt over that holds a note without it.
#[test]
fn a_note_whose_tags_cannot_be_read_is_held() {
    is_held("---\ntags: [#a, #b]\n---\nwords\n");
}

/// The list holds what search holds and no more: the word with no `#` is not the tag.
#[test]
fn a_note_that_only_says_the_word_is_listed() {
    let h = indexed(&[
        ("prose.md", "The no-ai tag is one to read up on.\n"),
        ("longer.md", "Bound for no-airline country.\n"),
    ]);
    assert_eq!(listed(&h, &[]), ["longer.md", "prose.md"]);
}

#[test]
fn a_caller_with_an_id_is_no_person_even_at_a_terminal() {
    let h = indexed(&[("held.md", "#no-ai\n"), ("open.md", "words\n")]);
    let ask = |args: &[&str], id: Option<&str>| {
        let mut brain = h.brain();
        brain
            .env("BRAIN_TEST_TERMINAL", "1")
            .arg("notes")
            .args(args);
        if let Some(id) = id {
            brain.env("BRAIN_CALLER", id);
        }
        let out = brain.output().unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    assert!(ask(&[], None).contains("held.md"));
    for said in [
        ask(&["--caller", "someone"], None),
        ask(&[], Some("someone")),
    ] {
        assert!(!said.contains("held.md"), "{said}");
        assert!(said.contains("open.md"), "{said}");
    }
}

#[test]
fn the_person_sees_a_held_note_in_its_place() {
    let h = indexed(&[
        ("new.md", &note("2026-12-03", "# New")),
        ("held.md", &note("2026-12-02", "# Held\n\n#no-ai")),
        ("old.md", &note("2026-12-01", "# Old")),
    ]);
    let said = seen(&h, &["--limit", "2"]);
    let lines: Vec<&str> = said.lines().collect();
    assert_eq!(lines.len(), 3, "{said}");
    assert!(lines[0].contains("  new.md  "), "{said}");
    assert!(lines[1].ends_with("  held.md  Held"), "{said}");
    assert_eq!(lines[2], MORE, "{said}");
}

#[test]
fn a_held_note_is_not_told_of_as_more_or_by_a_folder_or_a_day() {
    let h = indexed(&[
        ("open.md", &note("2026-12-10", "# Open")),
        ("studio/glaze.md", &note("2026-12-02", "# Glaze")),
        ("studio/tagged.md", &note("2026-12-03", "#no-ai")),
        ("vaulted/tagged.md", TAGGED),
    ]);
    assert_eq!(h.run(&["notes", "--limit", "2"]).lines().count(), 2);
    let (said, _) = tool(&h, json!({"limit": 2}));
    assert_eq!(said.lines().count(), 2, "{said}");
    let (said, err) = tool(&h, json!({"folder": "studio"}));
    assert!(!err, "{said}");
    assert_eq!(said.lines().count(), 1, "{said}");
    // A month and a day that hold held notes alone.
    let none = format!("No note brain indexes matches.\n{BY_DAY}");
    for days in [
        json!({"month": "2026-11"}),
        json!({"from": "2026-12-03", "to": "2026-12-03"}),
    ] {
        let (said, err) = tool(&h, days.clone());
        assert!(!err, "{days}: {said}");
        assert_eq!(said, none, "{days}");
    }
    // A folder that holds held notes alone is answered as one that is not there.
    for month in [None, Some("2026-11"), Some("2025-01")] {
        let said = |folder: &str| {
            let (said, err) = tool(&h, json!({"folder": folder, "month": month}));
            assert!(err, "{folder} {month:?}: {said}");
            said.replace(folder, "FOLDER")
        };
        assert_eq!(said("vaulted"), said("garden"), "{month:?}");
    }
    assert!(!refused(&h, &["--folder", "vaulted"]).contains("held"));
    assert!(seen(&h, &["--folder", "vaulted"]).contains("vaulted/tagged.md"));
}

/// `old.md` as the tool marks it when each of `later`, a path, a day and text, supersedes it.
fn mark_by(later: &[(&str, &str, &str)]) -> Option<String> {
    let mut notes = vec![("old.md".to_owned(), note("2026-11-01", "# Old"))];
    for (path, day, text) in later {
        let supersedes = format!("---\ndate: {day}\nsupersedes: old\n---\n{text}\n");
        notes.push((path.to_string(), supersedes));
    }
    let refs: Vec<(&str, &str)> = notes.iter().map(|(p, t)| (&**p, &**t)).collect();
    let (said, _) = tool(&indexed(&refs), json!({}));
    let (_, mark) = line_of(&said, "old.md").split_once(" overtaken_by=\"")?;
    Some(mark.trim_end_matches("\" />").to_owned())
}

#[test]
fn a_post_that_supersedes_a_note_hides_no_other_and_marks_nothing() {
    let own = ("later.md", "2026-12-01", "later");
    for post in [
        "rooms/squads/20261202T080000Z-p.md",
        "Rooms/squads/20261202T080000Z-p.md",
    ] {
        let post = (post, "2026-12-02", "a post");
        assert_eq!(mark_by(&[own, post]).as_deref(), Some("later.md"));
        assert_eq!(mark_by(&[post]), None);
    }
}

#[test]
fn of_several_notes_that_supersede_one_the_newest_untagged_one_makes_the_mark() {
    let first = ("first.md", "2026-12-01", "first");
    let second = ("second.md", "2026-12-02", "second");
    let tagged = ("tagged.md", "2026-12-03", "#no-ai");
    let mark = mark_by(&[first, second, tagged]);
    assert_eq!(mark.as_deref(), Some("second.md"));
    assert_eq!(mark_by(&[tagged]), None);
}

/// The tag taken off since the index says nothing of whether the note may be spoken of yet.
#[test]
fn an_edited_note_marks_nothing_when_the_index_holds_it_as_tagged() {
    let edited = |h: &Home| h.put("later.md", &format!("{LATER}edited\n"));
    for tagged in [
        "---\nsupersedes: old\ntags: [no-ai]\n---\nlater\n",
        "---\nsupersedes: old\ntag: no-ai\n---\nlater\n",
        "---\nsupersedes: old\n---\nlater #no-ai\n",
    ] {
        assert_eq!(mark_after(tagged, edited), None, "{tagged}");
    }
    assert_eq!(mark_after(LATER, edited).as_deref(), Some("later.md"));
}

#[test]
fn a_note_is_judged_by_its_tags_whatever_ends_its_lines() {
    let ends = |end: &str, more: &str| {
        format!("---\ndate: 2026-12-01\n{more}---\nwords\n").replace('\n', end)
    };
    let h = indexed(&[
        ("crlf.md", &ends("\r\n", "")),
        ("crlf-tagged.md", &ends("\r\n", "tags: [no-ai]\n")),
        ("cr-tagged.md", &ends("\r", "tags: [no-ai]\n")),
    ]);
    assert_eq!(listed(&h, &[]), ["crlf.md"]);
}

/// Bytes that are no text cannot be read as a note on any system, so what they say is not known.
#[test]
fn a_note_that_cannot_be_read_is_left_out() {
    let h = kept();
    fs::write(h.vault.path().join("studio-old/wheel.md"), [0xff, 0xfe, 0]).unwrap();
    assert!(!h.run(&["notes"]).contains("wheel"));
    let (said, err) = tool(&h, json!({"folder": "studio-old"}));
    assert!(err && said.contains("no folder studio-old"), "{said}");
}

#[test]
fn a_note_a_folder_or_a_file_took_the_place_of_is_gone() {
    let h = kept();
    let wheel = h.vault.path().join("studio-old/wheel.md");
    fs::remove_file(&wheel).unwrap();
    fs::create_dir(&wheel).unwrap();
    assert_eq!(h.run(&["notes"]).lines().count(), 3, "a folder at its path");
    fs::remove_dir_all(h.vault.path().join("studio-old")).unwrap();
    fs::write(h.vault.path().join("studio-old"), "x").unwrap();
    assert_eq!(
        h.run(&["notes"]).lines().count(),
        3,
        "a file for its folder"
    );
}

/// A folder swapped for a link since the index leads out of the vault, so what it leads to is not
/// named.
#[cfg(unix)]
#[test]
fn a_note_behind_a_link_is_held() {
    let h = kept();
    let away = h.home.path().join("away");
    fs::rename(h.vault.path().join("studio"), &away).unwrap();
    std::os::unix::fs::symlink(&away, h.vault.path().join("studio")).unwrap();
    assert_eq!(listed(&h, &[]), ["studio-old/wheel.md", "kiln.md"]);
}
