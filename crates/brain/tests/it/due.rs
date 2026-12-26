//! What `due` says beside review dates: the recent notes with something left open, which brain
//! cannot tell are still open.

use brain_platform::clock::{Clock, SystemClock};
use jiff::ToSpan;
use serde_json::json;

use super::Home;
use super::mcp::{Mcp, indexed};

const HEADING: &str = "Written in the last 14 days with something left open. brain cannot tell \
                       whether it has been settled since:";

fn days_ago(n: i64) -> String {
    SystemClock
        .today()
        .checked_sub(n.days())
        .unwrap()
        .to_string()
}

/// A note of riley's written `ago` days ago, holding `body`.
fn note(ago: i64, body: &str) -> String {
    format!("---\nowner: riley\ndate: {}\n---\n{body}\n", days_ago(ago))
}

const OPEN: &str = "## Open for Riley\n\n- a thing";

fn due(h: &Home) -> String {
    let (text, err) = Mcp::start(h).text("due", json!({}));
    assert!(!err, "{text}");
    text
}

fn built(notes: &[(&str, String)]) -> Home {
    let refs: Vec<(&str, &str)> = notes.iter().map(|(a, b)| (*a, b.as_str())).collect();
    indexed(&refs)
}

#[test]
fn recent_open_notes_are_listed_with_their_day() {
    let h = built(&[
        ("open.md", note(1, OPEN)),
        ("waiting.md", note(14, "### Still waiting on the bank\n\nx")),
        ("old.md", note(15, OPEN)),
        ("undated.md", "---\nowner: riley\n---\n## Open\n".into()),
        ("closed.md", note(1, "## Done\n\nopen the door, then wait")),
        ("other-words.md", note(1, "## Reopened and opening hours\n")),
        ("code.md", note(1, "```sh\n# open the file\n```")),
        ("hash.md", note(1, "#open is a tag, not a heading")),
        (
            "indented-text.md",
            note(1, "x\n open the door\n\topen it\n# \n"),
        ),
    ]);
    let text = due(&h);
    assert!(
        text.starts_with(&format!("Nothing of theirs is due.\n{HEADING}")),
        "{text}"
    );
    let listed: Vec<&str> = text.lines().filter(|l| l.contains("<note ")).collect();
    assert_eq!(listed.len(), 2, "{text}");
    assert!(
        listed[0].starts_with(&days_ago(1)) && listed[0].contains("open.md"),
        "{text}"
    );
    assert!(
        listed[1].starts_with(&days_ago(14)) && listed[1].contains("waiting.md"),
        "{text}"
    );
}

#[test]
fn a_heading_inside_a_code_block_is_not_one() {
    let h = built(&[
        ("tildes.md", note(1, "~~~\n## Open\n~~~")),
        ("mixed.md", note(1, "```\n~~~\n## Open\n```")),
        ("longer.md", note(1, "````\n```\n## Open\n````")),
        ("info.md", note(1, "```\n```sh\n## Open\n```")),
        ("inline.md", note(1, "```x``` is the command\n\n## Open")),
        ("after.md", note(1, "~~~sh\nls\n~~~~\n## Open")),
    ]);
    let text = due(&h);
    assert_eq!(text.matches("<note ").count(), 2, "{text}");
    assert!(
        text.contains("inline.md") && text.contains("after.md"),
        "{text}"
    );
}

#[test]
fn a_heading_is_read_as_markdown_reads_one() {
    let h = built(&[
        ("indented.md", note(1, "x\n\n  ## Open")),
        ("tab.md", note(1, "##\tOpen")),
        // Four spaces make code of the marks, which then holds nothing after it.
        ("after-code.md", note(1, "x:\n\n    ```\n\ntext\n\n## Open")),
        ("after-list.md", note(1, "- ```sh\n  ls\n  ```\n\n## Open")),
        ("in-list.md", note(1, "- ```sh\n  ## Open\n  ```")),
        (
            "in-nested.md",
            note(1, "10. ```\n    x\n    ```\n    ## Open"),
        ),
        // Marks four columns further in than the block's own close nothing.
        ("in-block.md", note(1, "```\n    ```\n## Open\n```")),
    ]);
    let text = due(&h);
    assert_eq!(text.matches("<note ").count(), 4, "{text}");
    assert!(!text.contains("in-"), "{text}");
}

#[test]
fn the_newest_written_is_listed_first() {
    let h = built(&[("a.md", note(9, OPEN)), ("z.md", note(1, OPEN))]);
    let text = due(&h);
    let first = text.lines().find(|l| l.contains("<note ")).unwrap();
    assert!(first.contains("z.md"), "{text}");
}

#[test]
fn a_note_gone_since_the_index_is_not_listed() {
    let h = built(&[("open.md", note(1, OPEN))]);
    std::fs::remove_file(h.vault.path().join("open.md")).unwrap();
    assert_eq!(due(&h), "Nothing of theirs is due.");
}

/// Silence would say nothing is open, so the person is told. A model is not: a note brain cannot
/// read may say `no-ai`.
#[test]
fn a_recent_note_that_cannot_be_read_is_counted_to_the_person() {
    let h = built(&[("open.md", note(1, OPEN))]);
    std::fs::write(h.vault.path().join("open.md"), [0xff, 0xfe]).unwrap();
    let person = |args: &[&str]| {
        let mut c = h.command();
        c.args(args).env("BRAIN_TEST_TERMINAL", "1");
        String::from_utf8(c.output().unwrap().stdout).unwrap()
    };
    assert_eq!(
        person(&["due"]),
        "nothing of yours is due\n1 recent note could not be read.\n"
    );
    assert!(person(&["due", "--json"]).contains("\"open_unread\": 1"));
    assert_eq!(due(&h), "Nothing of theirs is due.");
    assert_eq!(h.run(&["due"]), "nothing of yours is due\n");
    assert_eq!(h.json(&["due", "--json"])["open_unread"], 0);
}

/// A file shut since the index was made keeps its size and time, so its row still names it.
#[cfg(unix)]
#[test]
fn a_note_shut_since_the_index_is_counted_to_no_model() {
    use std::os::unix::fs::PermissionsExt;
    let h = built(&[("open.md", note(1, OPEN))]);
    let at = h.vault.path().join("open.md");
    std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o000)).unwrap();
    // Root reads any file, so there this says nothing.
    if std::fs::File::open(&at).is_ok() {
        return;
    }
    assert_eq!(h.run(&["due"]), "nothing of yours is due\n");
    assert_eq!(due(&h), "Nothing of theirs is due.");
    let mut c = h.command();
    c.args(["due"]).env("BRAIN_TEST_TERMINAL", "1");
    let person = String::from_utf8(c.output().unwrap().stdout).unwrap();
    assert!(
        person.contains("1 recent note could not be read."),
        "{person}"
    );
}

#[test]
fn a_note_another_corrects_or_supersedes_is_not_listed() {
    let h = built(&[
        ("corrected.md", note(2, OPEN)),
        ("superseded.md", note(2, OPEN)),
        (
            "fix.md",
            note(1, "x").replace("owner: riley\n", "owner: riley\ncorrects: corrected.md\n"),
        ),
        (
            "new.md",
            note(1, "x").replace(
                "owner: riley\n",
                "owner: riley\nsupersedes: superseded.md\n",
            ),
        ),
        ("still.md", note(2, OPEN)),
    ]);
    let text = due(&h);
    assert!(text.contains("still.md"), "{text}");
    assert!(
        !text.contains("corrected.md") && !text.contains("superseded.md"),
        "{text}"
    );
}

/// The loop the listing relies on: say it is settled once and it is gone.
#[test]
fn correcting_a_listed_note_takes_it_off() {
    let h = built(&[("open.md", note(2, OPEN))]);
    let mut m = Mcp::start(&h);
    let (text, err) = m.text(
        "correct",
        json!({"target": "open.md", "correction": "Done."}),
    );
    assert!(!err, "{text}");
    h.run(&["index"]);
    assert_eq!(due(&h), "Nothing of theirs is due.");
}

#[test]
fn only_the_persons_own_kept_notes_are_listed() {
    let h = built(&[
        ("theirs.md", note(1, OPEN).replace("riley", "sam")),
        ("private/mine.md", note(1, OPEN)),
        ("0-inbox/said.md", note(1, OPEN)),
        ("Working-Memory/-proj/copy.md", note(1, OPEN)),
    ]);
    assert_eq!(due(&h), "Nothing of theirs is due.");
}

/// A vault import marks nearly every note private to the company, and they are still the
/// person's own to hear about.
#[test]
fn a_note_the_company_may_not_see_is_still_the_persons_own() {
    let text = note(1, OPEN).replace("owner: riley\n", "owner: riley\nvisibility: private\n");
    let h = built(&[("kept.md", text)]);
    assert!(due(&h).contains("kept.md"));
}

#[test]
fn five_are_listed_and_the_rest_counted() {
    let notes: Vec<(String, String)> = (1..=7)
        .map(|n| (format!("n{n}.md"), note(n, OPEN)))
        .collect();
    let refs: Vec<(&str, &str)> = notes
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let text = due(&indexed(&refs));
    assert_eq!(text.matches("<note ").count(), 5, "{text}");
    assert!(text.contains("n5.md") && !text.contains("n6.md"), "{text}");
    assert!(text.ends_with("\n2 more not listed."), "{text}");
}

#[test]
fn a_full_review_queue_leaves_room_for_the_open_ones_inside_the_budget() {
    // Escaped, each `&` is five characters.
    let long = "&".repeat(900);
    let mut notes: Vec<(String, String)> = (0..40)
        .map(|n| {
            let text =
                format!("---\ntitle: Due {long}\nowner: riley\nreview: 2020-01-01\n---\nx\n");
            (format!("d{n}.md"), text)
        })
        .collect();
    notes.extend((1..=5).map(|n| {
        let text = note(n, OPEN).replace(
            "owner: riley\n",
            &format!("owner: riley\ntitle: Open {long}\n"),
        );
        (format!("o{n}.md"), text)
    }));
    let refs: Vec<(&str, &str)> = notes
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let text = due(&indexed(&refs));
    assert!(text.len() <= 9_500, "{}", text.len());
    assert!(text.starts_with("Due for review: 40 now"), "{text}");
    assert!(text.contains(HEADING), "{text}");
    assert!(text.contains("o1.md"), "{text}");
    assert!(text.contains("d0.md"), "{text}");
}

#[test]
fn five_long_paths_take_at_most_half_the_reply() {
    // Escaped, each `&` is five characters.
    let folder = "&".repeat(200);
    let mut notes: Vec<(String, String)> = (0..40)
        .map(|n| {
            let text = "---\nowner: riley\nreview: 2020-01-01\n---\nx\n".into();
            (format!("d{n}.md"), text)
        })
        .collect();
    notes.extend((1..=5).map(|n| (format!("{folder}/o{n}.md"), note(n, OPEN))));
    let refs: Vec<(&str, &str)> = notes
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let text = due(&indexed(&refs));
    let open = &text[text.find("\nWritten in").unwrap()..];
    assert!(text.len() <= 9_500, "{}", text.len());
    assert!(open.len() <= 4_750, "{}", open.len());
    assert!(open.ends_with(" more not listed."), "{open}");
}

#[test]
fn the_command_counts_the_open_notes_it_leaves_out() {
    let notes: Vec<(String, String)> = (1..=7)
        .map(|n| (format!("n{n}.md"), note(n, OPEN)))
        .collect();
    let refs: Vec<(&str, &str)> = notes
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let h = indexed(&refs);
    let said = h.run(&["due"]);
    assert!(said.contains("n5.md") && !said.contains("n6.md"), "{said}");
    assert!(said.ends_with("\n2 more not listed.\n"), "{said}");
    let out = h.json(&["due", "--json"]);
    assert_eq!(out["open"].as_array().unwrap().len(), 5, "{out}");
    assert_eq!(out["open_more"], 2, "{out}");
}

#[test]
fn the_command_prints_the_open_notes_too() {
    let h = built(&[
        ("open.md", note(1, OPEN)),
        (
            "due.md",
            "---\nowner: riley\nreview: 2020-01-01\n---\nx\n".into(),
        ),
    ]);
    let said = h.run(&["due"]);
    assert!(said.contains("due.md") && said.contains(HEADING), "{said}");
    assert!(
        said.contains(&format!("{}  open.md", days_ago(1))),
        "{said}"
    );
    let out = h.json(&["due", "--json"]);
    assert_eq!(out["due"][0]["path"], "due.md", "{out}");
    assert_eq!(out["open"][0]["path"], "open.md", "{out}");
    assert_eq!(out["open"][0]["said"], days_ago(1).as_str(), "{out}");
    assert_eq!(out["open_more"], 0, "{out}");
    let empty = built(&[]);
    assert_eq!(empty.run(&["due"]), "nothing of yours is due\n");
}

/// A queue of thousands would flood the terminal, or the AI reading it there.
#[test]
fn the_command_lists_the_oldest_and_counts_the_rest() {
    let notes: Vec<(String, String)> = (0..22)
        .map(|n| {
            let text = format!("---\nowner: riley\nreview: 2020-01-{:02}\n---\nx\n", n + 1);
            (format!("d{n:02}.md"), text)
        })
        .collect();
    let refs: Vec<(&str, &str)> = notes
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let h = indexed(&refs);
    let said = h.run(&["due"]);
    assert_eq!(said.lines().count(), 21, "{said}");
    assert!(
        said.contains("d19.md") && !said.contains("d20.md"),
        "{said}"
    );
    assert!(
        said.ends_with("\n2 more not listed: `brain due --within 14 --all` prints them all.\n"),
        "{said}"
    );
    let all = h.run(&["due", "--all"]);
    assert_eq!(all.lines().count(), 22, "{all}");
    assert!(!all.contains("not listed"), "{all}");
    let json = h.json(&["due", "--json"]);
    assert_eq!(json["due"].as_array().unwrap().len(), 22);
    // The hint printed for a window looking back is one the command takes.
    h.run(&["due", "--within", "-1", "--all"]);
}

/// What was told to brain about a note is never lost unsaid: a gone note that held a confirmation
/// is named for seven days, and then only a hash of its path is kept.
#[test]
fn a_lost_confirmation_is_named_for_seven_days() {
    let h = Home::new();
    h.init();
    h.put(
        "gate.md",
        "---\nowner: riley\nconfirmed: 2026-11-01\nreview: 2027-01-01\n---\nthe gate code is behind the mailbox\n",
    );
    h.run(&["index"]);
    std::fs::remove_file(h.vault.path().join("gate.md")).unwrap();
    h.run(&["index"]);
    h.run(&["index"]);
    let said = format!(
        "brain lost track of gate.md, which you had confirmed, given a review date and owned; it \
         went {}.",
        days_ago(0)
    );
    let mcp = due(&h);
    assert!(
        mcp.contains(" path=\"gate.md\" title=\"\" />, which you had confirmed, given a review date and owned; it went ")
            && mcp.contains(&format!("it went {}.", days_ago(0))),
        "{mcp}"
    );
    assert!(h.run(&["due"]).contains(&said), "{}", h.run(&["due"]));
    assert!(h.run(&["status"]).contains(&said), "{}", h.run(&["status"]));
    let json = h.json(&["due", "--json"]);
    assert_eq!(json["lost"][0]["path"], "gate.md");
    assert_eq!(
        json["lost"][0]["what"],
        json!(["confirmed", "given a review date", "owned"])
    );
    assert_eq!(h.json(&["status", "--json"])["lost"][0]["path"], "gate.md");
    let store =
        rusqlite::Connection::open(h.home.path().join("data").join(brain_index::files::BRAIN))
            .unwrap();
    let eight = SystemClock.now() - jiff::SignedDuration::from_hours(24 * 8);
    store
        .execute("UPDATE notes SET gone_at = ?1", [eight.to_string()])
        .unwrap();
    h.run(&["index"]);
    for text in [due(&h), h.run(&["due"]), h.run(&["status"])] {
        assert!(!text.contains("lost track"), "{text}");
    }
    let path: String = store
        .query_row("SELECT path FROM notes", [], |r| r.get(0))
        .unwrap();
    assert!(path.starts_with("sha256:"), "{path}");
}

#[test]
fn status_names_ten_lost_notes_and_counts_the_rest() {
    let h = Home::new();
    h.init();
    for n in 0..11 {
        h.put(
            &format!("key-{n:02}.md"),
            &format!("---\nowner: riley\n---\nkey {n}\n"),
        );
    }
    h.run(&["index"]);
    for n in 0..11 {
        std::fs::remove_file(h.vault.path().join(format!("key-{n:02}.md"))).unwrap();
    }
    h.run(&["index"]);
    h.run(&["index"]);
    let status = h.run(&["status"]);
    assert!(
        status.contains("lost track of key-09.md, which you had owned"),
        "{status}"
    );
    assert!(!status.contains("key-10.md"), "{status}");
    assert!(
        status.contains("and 1 more (`brain due` names them all)"),
        "{status}"
    );
    assert!(h.run(&["due"]).contains("lost track of key-10.md"));
}

const NOT_BUILT: &str =
    "search indexes not built; they build at the next `brain index` or when the daemon starts";

#[test]
fn status_says_when_the_search_indexes_are_not_built_and_the_next_pass_builds_them() {
    let h = Home::new();
    h.init();
    h.put(
        "a.md",
        "---\nowner: riley\nreview: 2020-01-01\n---\nalpha\n",
    );
    h.run(&["index"]);
    assert!(!h.run(&["status"]).contains(NOT_BUILT));
    assert_eq!(h.json(&["status", "--json"])["search_indexes_built"], true);

    let store = rusqlite::Connection::open(h.store_db()).unwrap();
    store
        .execute_batch("DROP INDEX notes_review; DROP INDEX notes_said;")
        .unwrap();
    assert!(h.run(&["status"]).contains(NOT_BUILT));
    assert_eq!(h.json(&["status", "--json"])["search_indexes_built"], false);
    assert!(h.run(&["due"]).contains("a.md"), "due answers without them");

    h.run(&["index"]);
    assert!(!h.run(&["status"]).contains(NOT_BUILT));
    assert_eq!(h.json(&["status", "--json"])["search_indexes_built"], true);
}
