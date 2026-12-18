//! Listing notes by date or folder, by command and by tool.

use std::fs;

use serde_json::{Value, json};

use crate::Home;
use crate::mcp::{Mcp, indexed};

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
    Mcp::start(h).text("list_notes", args)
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
fn a_limit_counts_what_it_leaves_out() {
    let h = kept();
    let said = h.run(&["notes", "--limit", "3"]);
    assert_eq!(said.lines().count(), 4, "{said}");
    assert_eq!(
        said.lines().last().unwrap(),
        "1 more not listed: narrow the dates or folder, or raise the limit (the tool names at most 100)."
    );
    assert!(
        !h.run(&["notes", "--limit", "4"])
            .contains("more not listed")
    );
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
    for folder in ["garden", "stud", "../studio", "kiln.md", "/", "/studio"] {
        let why = refused(&h, &["--folder", folder]);
        assert!(why.contains("no folder"), "{folder}: {why}");
    }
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
fn the_tool_takes_the_same_filters_and_gives_the_same_notes() {
    let h = kept();
    let (said, err) = tool(
        &h,
        json!({"month": "2026-12", "folder": "studio", "limit": 1}),
    );
    assert!(!err, "{said}");
    let lines: Vec<&str> = said.lines().collect();
    assert_eq!(lines.len(), 2, "{said}");
    assert!(lines[0].starts_with("<note id=\""), "{said}");
    assert!(
        lines[0].ends_with("path=\"studio/clay.md\" title=\"Clay order\" said=\"2026-12-15\" />"),
        "{said}"
    );
    assert_eq!(
        lines[1],
        "1 more not listed: narrow the dates or folder, or raise the limit (the tool names at most 100)."
    );
    let (said, _) = tool(&h, json!({"from": "2026-12-02", "to": "2026-12-09"}));
    assert!(said.contains("studio/glaze.md"), "{said}");
    assert!(said.contains("studio-old/wheel.md"), "{said}");
    assert!(!said.contains("clay.md"), "{said}");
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
    assert_eq!(said, "No note brain indexes matches.");
    let (said, _) = tool(&h, json!({"limit": 0}));
    assert!(said.starts_with("<note "), "{said}");
    assert_eq!(
        h.run(&["notes", "--month", "2025-01"]),
        "No note brain indexes matches.\n"
    );
}

const TAGGED: &str = "---\ndate: 2026-11-05\ntags: [no-ai]\n---\n# Tagged\n";

#[test]
fn a_tagged_note_is_not_counted_as_more() {
    let h = indexed(&[
        ("open.md", &note("2026-12-10", "# Open")),
        ("old.md", TAGGED),
    ]);
    assert_eq!(h.run(&["notes", "--limit", "1"]).lines().count(), 1);
    let (said, _) = tool(&h, json!({"limit": 1}));
    assert_eq!(said.lines().count(), 1, "{said}");
}

#[test]
fn a_folder_of_tagged_notes_is_refused_like_one_that_is_not_there() {
    let h = indexed(&[
        ("open.md", &note("2026-12-10", "# Open")),
        ("vaulted/x.md", TAGGED),
    ]);
    for args in [
        vec!["--folder", "vaulted"],
        vec!["--folder", "vaulted", "--month", "2025-01"],
    ] {
        let why = refused(&h, &args);
        assert!(why.contains("no folder vaulted"), "{why}");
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
fn the_tool_names_at_most_a_hundred_and_counts_the_rest() {
    let said = all_of(101, 1);
    assert_eq!(said.lines().count(), 101);
    assert!(said.ends_with("\n1 more not listed: narrow the dates or folder, or raise the limit (the tool names at most 100)."));
}

#[test]
fn what_the_tools_reply_has_no_room_for_is_counted() {
    let said = all_of(100, 180);
    assert!(said.len() <= 32_000, "{}", said.len());
    let named = said.lines().filter(|l| l.starts_with("<note ")).count();
    let last = said.lines().last().unwrap();
    assert!(named < 100, "{named}");
    assert!(
        last.starts_with(&format!("{} more not listed", 100 - named)),
        "{last}"
    );
}
