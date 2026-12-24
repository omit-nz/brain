//! Listing notes by date or folder, by command and by tool.

use std::fs;

use serde_json::{Value, json};

use crate::Home;
use crate::mcp::{Mcp, indexed};

const MORE: &str = "More not listed: narrow the dates or folder, or raise the limit.";

/// The tool's own, with the limit that only it has.
const MORE_BY_THE_TOOL: &str =
    "More not listed: narrow the dates or folder, or raise the limit (the tool names at most 100).";

/// What the tool says in its place when a higher limit would list no more.
const MORE_BY_COMMAND: &str = "More not listed: narrow the dates or folder. The tool names no more \
                               than this at once; `brain notes --limit` at the command line lists \
                               more.";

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

/// The line that counts the held notes.
fn held(count: usize) -> String {
    format!("{count} held from AI, and left out.")
}

const PROSE: &str = "The no-ai tag is one to read up on.\n";

/// What a mark says in place of a name it does not give.
const UNTOLD: &str = "a note that could not be checked";

/// Checks that a note of `text` is only counted to a program, and marked for the person.
fn is_held(text: &str) {
    let h = indexed(&[("note.md", text), ("open.md", "words\n")]);
    let (said, err) = tool(&h, json!({}));
    assert!(!err, "{said}");
    let (first, rest) = said.split_once('\n').expect(&said);
    assert!(first.contains("path=\"open.md\""), "{said}");
    assert_eq!(rest, held(1), "the tool");
    let said = h.run(&["notes"]);
    let (first, rest) = said.split_once('\n').unwrap();
    assert!(first.contains("  open.md  "), "{said}");
    assert_eq!(rest.trim_end(), held(1), "the command");
    let said = seen(&h, &[]);
    assert_eq!(said.lines().count(), 3, "{said}");
    let at = said.lines().position(|l| l.contains("  note.md  "));
    let under = said.lines().nth(at.expect(&said) + 1);
    assert_eq!(under, Some("    held from AI"), "{said}");
}

#[test]
fn a_note_with_the_word_in_a_frontmatter_comment_is_held() {
    is_held("---\ntitle: t\n# no-ai: client call\n---\nwords\n");
}

#[test]
fn a_note_with_the_word_after_a_dash_is_held() {
    is_held("-#no-ai\n");
}

#[test]
fn a_note_with_the_word_as_its_only_frontmatter_is_held() {
    is_held("---\ntags:no-ai\n---\nwords\n");
}

#[test]
fn a_note_that_only_mentions_the_word_is_held() {
    is_held(PROSE);
}

#[test]
fn a_note_with_the_word_in_upper_case_is_held() {
    is_held("Said to be NO-AI by its writer.\n");
}

#[test]
fn a_note_with_the_word_inside_a_longer_one_is_held() {
    is_held("Bound for no-airline country.\n");
}

/// The tag is read from the whole frontmatter, so doubt over that holds a note without the word.
#[test]
fn a_note_whose_tags_cannot_be_read_is_held() {
    is_held("---\ntags: [#a, #b]\n---\nwords\n");
}

#[test]
fn a_caller_with_an_id_is_no_person_even_at_a_terminal() {
    let h = indexed(&[("prose.md", PROSE), ("open.md", "words\n")]);
    let ask = |more: &dyn Fn(&mut assert_cmd::Command)| {
        let mut brain = h.brain();
        brain.env("BRAIN_TEST_TERMINAL", "1").arg("notes");
        more(&mut brain);
        let out = brain.output().unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    assert!(ask(&|_| ()).contains("prose.md"));
    for said in [
        ask(&|brain| {
            brain.args(["--caller", "someone"]);
        }),
        ask(&|brain| {
            brain.env("BRAIN_CALLER", "someone");
        }),
        ask(&|brain| {
            brain.env("BRAIN_CALLER", "");
        }),
        #[cfg(unix)]
        ask(&|brain| {
            use std::os::unix::ffi::OsStrExt;
            brain.env("BRAIN_CALLER", std::ffi::OsStr::from_bytes(&[0xff]));
        }),
    ] {
        assert!(!said.contains("prose"), "{said}");
        assert_eq!(said.lines().last(), Some(&*held(1)), "{said}");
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
    assert_eq!(lines.len(), 4, "{said}");
    assert!(lines[0].contains("  new.md  "), "{said}");
    assert!(lines[1].ends_with("  held.md  Held"), "{said}");
    assert_eq!(lines[2..], ["    held from AI", MORE], "{said}");
}

#[test]
fn the_whole_list_counts_every_held_note_whatever_the_limit() {
    let h = indexed(&[
        ("a.md", &note("2026-12-05", "no-ai")),
        ("b.md", &note("2026-12-04", "words")),
        ("c.md", &note("2026-12-03", "no-ai")),
        ("d.md", &note("2026-12-02", "words")),
        ("e.md", &note("2026-12-01", "no-ai")),
    ]);
    let after = |said: &str| said.split_once('\n').unwrap().1.trim_end().to_owned();
    let (said, _) = tool(&h, json!({"limit": 1}));
    assert_eq!(after(&said), format!("{MORE_BY_THE_TOOL}\n{}", held(3)));
    let said = h.run(&["notes", "--limit", "1"]);
    assert_eq!(after(&said), format!("{MORE}\n{}", held(3)));
    let (said, _) = tool(&h, json!({}));
    assert_eq!(said.lines().last(), Some(&*held(3)), "{said}");
}

#[test]
fn a_held_note_that_changed_since_the_index_waits_for_it() {
    let h = indexed(&[("a.md", "# Quince\n"), ("open.md", "words\n")]);
    h.put("a.md", "# Quince\n\nno-ai\n");
    let said = seen(&h, &[]);
    assert_eq!(said.lines().count(), 1, "{said}");
    assert!(!said.contains("a.md"), "{said}");
    h.run(&["index"]);
    assert!(seen(&h, &[]).contains("  a.md  Quince\n    held from AI\n"));
}

#[test]
fn a_mark_names_a_held_note_only_to_the_person() {
    let h = indexed(&[
        ("old.md", "# Old\n"),
        ("later.md", "---\nsupersedes: old\n---\non the no-ai tag\n"),
    ]);
    let (said, _) = tool(&h, json!({}));
    let unnamed = format!(" overtaken_by=\"{UNTOLD}\" />");
    assert!(line_of(&said, "old.md").ends_with(&unnamed), "{said}");
    assert!(!said.contains("later"), "{said}");
    let said = h.run(&["notes"]);
    let unnamed = format!("\n    overtaken by {UNTOLD}\n");
    assert!(said.contains(&unnamed) && !said.contains("later"), "{said}");
    let said = seen(&h, &[]);
    assert!(
        said.contains("  Old\n    overtaken by later.md\n"),
        "{said}"
    );
}

/// An older one named in its place would read as current.
#[test]
fn a_newer_note_held_for_the_word_alone_lets_no_older_one_make_the_mark() {
    let marks = |newer: &str| {
        let by =
            |day: &str, text: &str| format!("---\ndate: {day}\nsupersedes: old\n---\n{text}\n");
        let h = indexed(&[
            ("old.md", &note("2026-11-01", "# Old")),
            ("first.md", &by("2026-12-01", "first")),
            ("second.md", &by("2026-12-02", newer)),
        ]);
        let (tool, _) = tool(&h, json!({}));
        let (_, by_tool) = line_of(&tool, "old.md")
            .split_once(" overtaken_by=\"")
            .expect(&tool);
        let by_command = |said: String| {
            let (_, by) = said.split_once("    overtaken by ").expect(&said);
            by.lines().next().unwrap().to_owned()
        };
        [
            by_tool.trim_end_matches("\" />").to_owned(),
            by_command(h.run(&["notes"])),
            by_command(seen(&h, &[])),
        ]
    };
    assert_eq!(marks(PROSE), [UNTOLD, UNTOLD, "second.md"]);
    assert_eq!(marks("#no-ai"), ["first.md", "first.md", "second.md"]);
}

/// The index holds the first as tagged, which is nothing to keep from the person.
#[test]
fn a_note_that_cannot_be_read_is_counted_as_not_checked_for_the_person() {
    let h = indexed(&[("a.md", TAGGED), ("open.md", "words\n")]);
    fs::write(h.vault.path().join("a.md"), [0xff, 0xfe, 0x00]).unwrap();
    let said = seen(&h, &[]);
    assert_eq!(said.lines().last(), Some(UNCHECKED), "{said}");
    assert!(!said.contains("a.md"), "{said}");
    let (said, _) = tool(&h, json!({}));
    assert_eq!(said.lines().count(), 1, "{said}");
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
fn the_command_says_when_background_updating_is_not_running() {
    let behind = "brain's background updating is not running, so notes added or changed since the \
                  last index may be missing or out of date here.\n";
    let h = kept();
    // What stderr says, of a run that lists every note or one that is refused and lists none.
    let said = |args: &[&str], answers: bool| {
        let out = h.brain().arg("notes").args(args).output().unwrap();
        assert_eq!(out.status.success(), answers, "{args:?}: {out:?}");
        let listed = String::from_utf8(out.stdout).unwrap();
        let lines = if answers { 4 } else { 0 };
        assert_eq!(listed.lines().count(), lines, "{args:?}: {listed}");
        String::from_utf8(out.stderr).unwrap()
    };
    assert_eq!(said(&[], true), behind);
    let garden = said(&["--folder", "garden"], false);
    assert!(garden.starts_with(behind), "{garden}");
    assert!(garden.contains("no folder garden"), "{garden}");
    let never = said(&["--month", "never"], false);
    assert!(!never.contains("updating"), "no index was asked: {never}");
    let daemon = crate::daemon::Daemon::start_with(&h, &[]);
    daemon.wait_for_passes(1);
    assert_eq!(said(&[], true), "");
    let garden = said(&["--folder", "garden"], false);
    assert!(!garden.contains("updating"), "{garden}");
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

/// The description claims no more than a reply gives, and speaks of this list alone.
#[test]
fn the_tool_says_that_only_the_whole_list_counts_the_held() {
    let h = indexed(&[]);
    let r = Mcp::start(&h).request("tools/list", json!({}));
    let tools = r["result"]["tools"].as_array().unwrap();
    let tool = tools.iter().find(|t| t["name"] == "list_notes").unwrap();
    let said = tool["description"].as_str().unwrap();
    let counted = "Only a list with no folder and no dates says how many were held";
    assert!(said.contains(counted), "{said}");
    assert!(said.contains("even inside a longer word"), "{said}");
    assert!(!said.contains("search") && !said.contains("show"), "{said}");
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

#[test]
fn the_command_marks_an_overtaken_note_as_the_tool_does() {
    let h = indexed(&[
        ("old.md", "point the quince at the copy\n"),
        ("r&d.md", "---\nsupersedes: old\n---\nlater\n"),
    ]);
    let mark = |evicted: &str| {
        let mut brain = h.brain();
        brain.env("BRAIN_TEST_EVICTED", evicted).arg("notes");
        let said = String::from_utf8(brain.output().unwrap().stdout).unwrap();
        let mut lines = said.lines();
        lines.find(|l| l.contains("  old.md  ")).expect(&said);
        assert_eq!(said.matches("overtaken by").count(), 1, "{said}");
        lines.next().unwrap_or_default().to_owned()
    };
    assert_eq!(mark(""), "    overtaken by r&d.md");
    assert_eq!(
        mark("r&d.md"),
        "    overtaken by a note that could not be checked"
    );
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

/// Whether such a note is tagged is not known, so the mark stands and does not name it.
#[test]
fn a_note_that_supersedes_one_and_cannot_be_checked_is_marked_without_its_name() {
    let untold = " overtaken_by=\"a note that could not be checked\" />";
    let later = "---\ndate: 2026-12-01\nsupersedes: old\n---\n# Quince ledger\n";
    let h = indexed(&[
        ("old.md", &note("2026-11-01", "# Old")),
        ("later.md", later),
    ]);
    let november = json!({"month": "2026-11"});
    let marked = |h: &Home, evicted: &str| {
        let mut m = Mcp::start_with(h, &[("BRAIN_TEST_EVICTED", evicted)]);
        let (said, err) = asked(&mut m, november.clone());
        assert!(!err, "{said}");
        assert!(
            !said.contains("later.md") && !said.contains("Quince"),
            "{said}"
        );
        line_of(&said, "old.md").ends_with(untold)
    };
    assert!(marked(&h, "later.md"), "evicted");
    let file = h.vault.path().join("later.md");
    fs::write(&file, [0xff, 0xfe, 0x00]).unwrap();
    assert!(marked(&h, ""), "unreadable");
    h.put("later.md", &format!("{later}more\n"));
    assert!(marked(&h, ""), "edited since the index");
    // The file as it is now says that it is tagged, so nothing is said of it.
    h.put("later.md", &format!("{later}#no-ai\n"));
    assert!(!marked(&h, ""), "edited and tagged");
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

/// `old.md` marked by the tool when each of `later`, a path and a day, supersedes it and reads
/// `text` besides.
fn mark_by(later: &[(&str, &str, &str)], evicted: &str) -> Option<String> {
    let mut notes = vec![("old.md".to_owned(), note("2026-11-01", "# Old"))];
    for (path, day, text) in later {
        let supersedes = format!("---\ndate: {day}\nsupersedes: old\n---\n{text}\n");
        notes.push((path.to_string(), supersedes));
    }
    let refs: Vec<(&str, &str)> = notes.iter().map(|(p, t)| (&**p, &**t)).collect();
    let h = indexed(&refs);
    let mut m = Mcp::start_with(&h, &[("BRAIN_TEST_EVICTED", evicted)]);
    let (said, _) = asked(&mut m, json!({}));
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
        assert_eq!(mark_by(&[own, post], "").as_deref(), Some("later.md"));
        assert_eq!(mark_by(&[post], ""), None);
    }
}

#[test]
fn of_several_notes_that_supersede_one_the_newest_untagged_one_makes_the_mark() {
    let first = ("first.md", "2026-12-01", "first");
    let second = ("second.md", "2026-12-02", "second");
    let tagged = ("tagged.md", "2026-12-03", "#no-ai");
    let mark = |by: &[_], evicted| mark_by(by, evicted);
    assert_eq!(
        mark(&[first, second, tagged], "").as_deref(),
        Some("second.md")
    );
    assert_eq!(
        mark(&[first, second, tagged], "second.md").as_deref(),
        Some("a note that could not be checked"),
        "an older one would read as current"
    );
    assert_eq!(
        mark(&[first, second, tagged], "first.md").as_deref(),
        Some("second.md"),
        "only an older one cannot be checked"
    );
    assert_eq!(
        mark(&[first, tagged], "first.md").as_deref(),
        Some("a note that could not be checked")
    );
    assert_eq!(mark(&[tagged], ""), None);
}

/// `second.md` is the newer of two notes that supersede `old.md`. Only while it may still stand
/// does it keep `first.md` from being named.
#[test]
fn a_newer_note_that_changed_hides_an_older_one_only_while_it_may_stand() {
    let second =
        |more: &str| format!("---\ndate: 2026-12-02\nsupersedes: old\n---\nsecond {more}\n");
    let mark = |indexed_as: &str, change: &dyn Fn(&Home)| {
        let first = "---\ndate: 2026-12-01\nsupersedes: old\n---\nfirst\n";
        let h = indexed(&[
            ("old.md", &note("2026-11-01", "# Old")),
            ("first.md", first),
            ("second.md", &second(indexed_as)),
        ]);
        change(&h);
        let (said, _) = tool(&h, json!({}));
        let (_, mark) = line_of(&said, "old.md")
            .split_once(" overtaken_by=\"")
            .unwrap();
        mark.trim_end_matches("\" />").to_owned()
    };
    let untold = "a note that could not be checked";
    let at = |h: &Home| h.vault.path().join("second.md");
    let edited = |h: &Home| h.put("second.md", &second("edited"));
    assert_eq!(mark("", &edited), untold, "edited");
    let unreadable = |h: &Home| fs::write(at(h), [0xff, 0xfe, 0x00]).unwrap();
    assert_eq!(mark("", &unreadable), untold, "unreadable");
    assert_eq!(mark("#no-ai", &edited), "first.md", "tagged when indexed");
    let tagged = |h: &Home| h.put("second.md", &second("#no-ai"));
    assert_eq!(mark("", &tagged), "first.md", "tagged now");
    let deleted = |h: &Home| fs::remove_file(at(h)).unwrap();
    assert_eq!(mark("", &deleted), "first.md", "deleted");
    #[cfg(unix)]
    {
        let linked = |h: &Home| {
            let away = h.home.path().join("away.md");
            fs::rename(at(h), &away).unwrap();
            std::os::unix::fs::symlink(&away, at(h)).unwrap();
        };
        assert_eq!(mark("", &linked), "first.md", "a link");
    }
}

/// The tag taken off since the index says nothing of whether the note may be spoken of yet.
#[test]
fn an_edited_note_marks_nothing_when_the_index_holds_it_as_tagged() {
    let edited = |h: &Home| h.put("later.md", &format!("{LATER}edited\n"));
    for tagged in [
        "---\nsupersedes: old\ntags: [no-ai]\n---\nlater\n",
        "---\nsupersedes: old\ntags: ledger, no-ai\n---\nlater\n",
        "---\nsupersedes: old\n---\nlater #no-ai\n",
    ] {
        assert_eq!(mark_after(tagged, edited), None, "{tagged}");
    }
    let untold = Some("a note that could not be checked");
    assert_eq!(mark_after(LATER, edited).as_deref(), untold);
    // The index does not hold this key, so all that is known is that the note changed.
    let older = "---\nsupersedes: old\ntag: no-ai\n---\nlater\n";
    assert_eq!(mark_after(older, edited).as_deref(), untold);
}

/// A changed note is judged by what the index holds of it, not by a word it now reads.
#[test]
fn a_note_edited_to_the_bare_word_marks_nothing_when_the_index_holds_it_as_tagged() {
    let bare = |h: &Home| h.put("later.md", &format!("{LATER}no-ai\n"));
    assert_eq!(mark_after(&format!("{LATER}#no-ai\n"), bare), None);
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

#[test]
fn a_tagged_note_is_counted_as_held_and_not_as_more() {
    let h = indexed(&[
        ("open.md", &note("2026-12-10", "# Open")),
        ("old.md", TAGGED),
    ]);
    let (tool, _) = tool(&h, json!({"limit": 1}));
    for said in [h.run(&["notes", "--limit", "1"]), tool] {
        assert_eq!(said.lines().count(), 2, "{said}");
        assert_eq!(said.lines().last(), Some(&*held(1)), "{said}");
    }
}

#[test]
fn a_list_by_folder_or_day_says_nothing_of_held_notes() {
    let h = indexed(&[
        ("studio/glaze.md", &note("2026-12-02", "# Glaze")),
        ("studio/tagged.md", &note("2026-12-03", "#no-ai")),
        ("studio/prose.md", &note("2026-12-03", PROSE)),
        ("vaulted/tagged.md", TAGGED),
        ("vaulted/prose.md", &note("2026-11-05", PROSE)),
    ]);
    let none = format!("No note brain indexes matches.\n{BY_DAY}");
    let (said, err) = tool(&h, json!({"folder": "studio"}));
    assert!(!err, "{said}");
    assert_eq!(said.lines().count(), 1, "{said}");
    let said = h.run(&["notes", "--folder", "studio"]);
    assert_eq!(said.lines().count(), 1, "{said}");
    // A day and a month that hold held notes alone.
    for (args, asked) in [
        (
            ["--from", "2026-12-03"],
            json!({"from": "2026-12-03", "to": "2026-12-03"}),
        ),
        (["--month", "2026-11"], json!({"month": "2026-11"})),
    ] {
        let (said, err) = tool(&h, asked.clone());
        assert!(!err, "{asked}: {said}");
        assert_eq!(said, none, "{asked}");
        let said = h.run(&["notes", args[0], args[1]]);
        assert_eq!(said.trim_end(), none, "{args:?}");
    }
    let (said, _) = tool(&h, json!({"month": "2026-12"}));
    assert_eq!(said.lines().count(), 2, "{said}");
    assert_eq!(said.lines().last(), Some(BY_DAY), "{said}");
    let refused_as = "no folder vaulted holds a note brain can list";
    for asked in [
        json!({"folder": "vaulted"}),
        json!({"folder": "vaulted", "month": "2026-11"}),
        // A month none of its notes is of.
        json!({"folder": "vaulted", "month": "2025-01"}),
    ] {
        let (said, err) = tool(&h, asked.clone());
        assert!(err, "{asked}: {said}");
        assert_eq!(said, refused_as, "{asked}");
    }
    for args in [&[][..], &["--month", "2026-11"], &["--month", "2025-01"]] {
        let args = [&["--folder", "vaulted"][..], args].concat();
        let why = refused(&h, &args);
        assert!(why.contains(refused_as), "{args:?}: {why}");
        assert!(!why.contains("held"), "{args:?}: {why}");
    }
}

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
    assert!(said.ends_with(&format!("\n{MORE_BY_COMMAND}")), "{said}");
}

#[test]
fn what_the_tools_reply_has_no_room_for_is_said_to_be_left() {
    let said = all_of(100, 180);
    assert!(said.len() <= 32_000, "{}", said.len());
    let named = said.lines().filter(|l| l.starts_with("<note ")).count();
    let last = said.lines().last().unwrap();
    assert!(named < 100, "{named}");
    assert_eq!(last, MORE_BY_COMMAND);
}

const UNCHECKED: &str = "1 not checked: its file is not on this computer or could not be read, so \
                         it is left out.";

#[test]
fn an_evicted_note_is_left_out_and_said_to_be_unchecked() {
    let h = kept();
    let out = h
        .brain()
        .env("BRAIN_TEST_EVICTED", "clay.md")
        .args(["notes", "--folder", "studio"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let said = String::from_utf8(out.stdout).unwrap();
    assert!(said.contains("studio/glaze.md"), "{said}");
    assert!(!said.contains("clay"), "{said}");
    assert_eq!(said.lines().last(), Some(UNCHECKED), "{said}");
    let mut m = Mcp::start_with(&h, &[("BRAIN_TEST_EVICTED", "clay.md")]);
    let (said, err) = asked(&mut m, json!({"folder": "studio"}));
    assert!(!err, "{said}");
    assert!(said.contains("path=\"studio/glaze.md\""), "{said}");
    assert!(!said.contains("clay"), "{said}");
    assert_eq!(said.lines().last(), Some(UNCHECKED), "{said}");
}

/// Only Windows lets a program mark a file as a sync service that evicts it does.
#[cfg(windows)]
#[test]
fn a_file_marked_offline_is_left_out_and_said_to_be_unchecked() {
    let h = kept();
    let folder = ["notes", "--folder", "studio-old"];
    assert!(h.run(&folder).contains("wheel.md"));
    let set = std::process::Command::new("attrib")
        .arg("+O")
        .arg(h.vault.path().join("studio-old").join("wheel.md"))
        .status()
        .unwrap();
    assert!(set.success());
    assert_eq!(h.run(&folder).trim_end(), UNCHECKED);
}

#[test]
fn an_empty_evicted_name_evicts_nothing() {
    let h = kept();
    let mut m = Mcp::start_with(&h, &[("BRAIN_TEST_EVICTED", "")]);
    let (said, _) = asked(&mut m, json!({}));
    assert_eq!(said.lines().count(), 4, "{said}");
    assert!(!said.contains("not checked"), "{said}");
}

#[test]
fn a_folder_of_evicted_notes_is_not_refused() {
    let h = kept();
    let mut m = Mcp::start_with(&h, &[("BRAIN_TEST_EVICTED", "wheel.md")]);
    let (said, err) = asked(&mut m, json!({"folder": "studio-old"}));
    assert!(!err, "{said}");
    assert_eq!(said, UNCHECKED);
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
    let mut m = Mcp::start_with(&h, &[("BRAIN_TEST_EVICTED", "cr-tagged.md")]);
    let (said, _) = asked(&mut m, json!({}));
    assert_eq!(said.lines().count(), 2, "{said}");
    assert_eq!(said.lines().last(), Some(&*held(1)), "{said}");
}

/// Nothing is said of it: not that it is held, nor that it was not checked.
#[test]
fn a_tagged_note_whose_file_cannot_be_read_is_left_out_unsaid() {
    let h = indexed(&[
        ("open.md", &note("2026-10-01", "# Open")),
        ("ledger/held.md", TAGGED),
    ]);
    let refusal = "no folder ledger holds a note brain can list";
    let check = |evicted: &str, why: &str| {
        let mut m = Mcp::start_with(&h, &[("BRAIN_TEST_EVICTED", evicted)]);
        let (said, err) = asked(&mut m, json!({"folder": "ledger"}));
        assert!(err, "{why}: {said}");
        assert_eq!(said, refusal, "{why}");
        let (said, err) = asked(&mut m, json!({"month": "2026-11"}));
        assert!(!err, "{why}: {said}");
        let none = format!("No note brain indexes matches.\n{BY_DAY}");
        assert_eq!(said, none, "{why}");
    };
    check("held.md", "evicted");
    fs::write(h.vault.path().join("ledger/held.md"), [0xff, 0xfe, 0x00]).unwrap();
    check("", "unreadable");
}

#[test]
fn a_tagged_note_whose_file_cannot_be_read_marks_nothing() {
    let first = ("first.md", "2026-12-01", "first");
    let tagged = ("tagged.md", "2026-12-02", "#no-ai");
    assert_eq!(mark_by(&[tagged], "tagged.md"), None);
    let mark = mark_by(&[first, tagged], "tagged.md");
    assert_eq!(mark.as_deref(), Some("first.md"));
}

/// Bytes that are no text cannot be read as a note on any system, whoever runs the test.
#[test]
fn a_note_that_cannot_be_read_is_said_to_be_unchecked() {
    let h = kept();
    let wheel = h.vault.path().join("studio-old/wheel.md");
    fs::write(&wheel, [0xff, 0xfe, 0x00]).unwrap();
    let (said, err) = tool(&h, json!({"folder": "studio-old"}));
    assert!(!err, "{said}");
    assert_eq!(said, UNCHECKED);
    let said = h.run(&["notes"]);
    assert_eq!(said.lines().count(), 4, "{said}");
    assert_eq!(said.lines().last(), Some(UNCHECKED), "{said}");
    fs::write(h.vault.path().join("kiln.md"), [0xff, 0xfe, 0x00]).unwrap();
    let said = h.run(&["notes"]);
    assert_eq!(
        said.lines().last(),
        Some(
            "2 not checked: their files are not on this computer or could not be read, so they \
             are left out."
        ),
        "{said}"
    );
}

/// What took the note's place is no note that could not be read.
#[test]
fn a_note_a_folder_or_a_file_took_the_place_of_is_gone() {
    let h = kept();
    let wheel = h.vault.path().join("studio-old/wheel.md");
    fs::remove_file(&wheel).unwrap();
    fs::create_dir(&wheel).unwrap();
    let said = h.run(&["notes"]);
    assert_eq!(said.lines().count(), 3, "a folder at its path: {said}");
    assert!(
        !said.contains("not checked"),
        "a folder at its path: {said}"
    );
    fs::remove_dir_all(h.vault.path().join("studio-old")).unwrap();
    fs::write(h.vault.path().join("studio-old"), "x").unwrap();
    let said = h.run(&["notes"]);
    assert_eq!(said.lines().count(), 3, "a file for its folder: {said}");
    assert!(
        !said.contains("not checked"),
        "a file for its folder: {said}"
    );
}

#[cfg(unix)]
#[test]
fn a_note_without_permission_to_read_is_said_to_be_unchecked() {
    use std::os::unix::fs::PermissionsExt;
    let h = kept();
    let wheel = h.vault.path().join("studio-old/wheel.md");
    fs::set_permissions(&wheel, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(&wheel).is_ok() {
        // Root reads it all the same.
        return;
    }
    let said = h.run(&["notes", "--folder", "studio-old"]);
    assert_eq!(said.trim_end(), UNCHECKED);
}

/// A folder swapped for a link since the index leads out of the vault, so what it leads to is
/// neither named nor counted, wherever its bytes are.
#[cfg(unix)]
#[test]
fn a_note_behind_a_link_is_held_and_not_said_to_be_unchecked() {
    let h = kept();
    let away = h.home.path().join("away");
    fs::rename(h.vault.path().join("studio"), &away).unwrap();
    std::os::unix::fs::symlink(&away, h.vault.path().join("studio")).unwrap();
    let mut m = Mcp::start_with(&h, &[("BRAIN_TEST_EVICTED", "clay.md")]);
    let (said, err) = asked(&mut m, json!({}));
    assert!(!err, "{said}");
    assert_eq!(said.lines().count(), 2, "{said}");
    assert!(!said.contains("not checked"), "{said}");
}
