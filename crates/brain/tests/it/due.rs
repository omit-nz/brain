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

/// A note of robin's written `ago` days ago, holding `body`.
fn note(ago: i64, body: &str) -> String {
    format!("---\nowner: robin\ndate: {}\n---\n{body}\n", days_ago(ago))
}

const OPEN: &str = "## Open for Robin\n\n- a thing";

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
        ("undated.md", "---\nowner: robin\n---\n## Open\n".into()),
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

/// Silence would say nothing is open.
#[test]
fn a_recent_note_that_cannot_be_read_is_counted() {
    let h = built(&[("open.md", note(1, OPEN))]);
    std::fs::write(h.vault.path().join("open.md"), [0xff, 0xfe]).unwrap();
    assert_eq!(
        due(&h),
        "Nothing of theirs is due.\n1 recent note could not be read."
    );
    assert_eq!(
        h.run(&["due"]),
        "nothing of yours is due\n1 recent note could not be read.\n"
    );
    assert_eq!(h.json(&["due", "--json"])["open_unread"], 1);
}

#[test]
fn a_note_another_corrects_or_supersedes_is_not_listed() {
    let h = built(&[
        ("corrected.md", note(2, OPEN)),
        ("superseded.md", note(2, OPEN)),
        (
            "fix.md",
            note(1, "x").replace("owner: robin\n", "owner: robin\ncorrects: corrected.md\n"),
        ),
        (
            "new.md",
            note(1, "x").replace(
                "owner: robin\n",
                "owner: robin\nsupersedes: superseded.md\n",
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
        ("theirs.md", note(1, OPEN).replace("robin", "sam")),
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
    let text = note(1, OPEN).replace("owner: robin\n", "owner: robin\nvisibility: private\n");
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
                format!("---\ntitle: Due {long}\nowner: robin\nreview: 2020-01-01\n---\nx\n");
            (format!("d{n}.md"), text)
        })
        .collect();
    notes.extend((1..=5).map(|n| {
        let text = note(n, OPEN).replace(
            "owner: robin\n",
            &format!("owner: robin\ntitle: Open {long}\n"),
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
            let text = "---\nowner: robin\nreview: 2020-01-01\n---\nx\n".into();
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
            "---\nowner: robin\nreview: 2020-01-01\n---\nx\n".into(),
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
            let text = format!("---\nowner: robin\nreview: 2020-01-{:02}\n---\nx\n", n + 1);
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
        "---\nowner: robin\nconfirmed: 2026-11-01\nreview: 2027-01-01\n---\nthe gate code is behind the mailbox\n",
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
        rusqlite::Connection::open(h.home.path().join("data").join(brain_index::files::STORE))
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
            &format!("---\nowner: robin\n---\nkey {n}\n"),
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

fn today() -> String {
    days_ago(0)
}

/// A search for the words of `target`'s name shows it, then the person says it is still true.
fn confirm(h: &Home, target: &str) {
    let mut m = Mcp::start(h);
    let (found, err) = m.text(
        "search_my_brain",
        json!({ "query": target.trim_end_matches(".md") }),
    );
    assert!(!err && found.contains(target), "{found}");
    let (said, err) = m.text("confirm", json!({ "target": target }));
    assert!(!err, "{said}");
}

const GATE: &str = "---\nowner: robin\n---\nthe gate code\nis behind the mailbox\n";

/// `gate.md` and `still.md` confirmed, then `gate.md`'s body changed and indexed.
fn changed_gate() -> Home {
    let h = built(&[
        ("gate.md", GATE.into()),
        (
            "still.md",
            "---\nowner: robin\n---\nthe still words\n".into(),
        ),
    ]);
    confirm(&h, "gate.md");
    confirm(&h, "still.md");
    h.put(
        "gate.md",
        "---\nowner: robin\n---\nthe gate code\nis under the brick by the shed\n",
    );
    h.run(&["index"]);
    h
}

#[test]
fn due_lists_a_note_changed_since_it_was_confirmed() {
    let h = changed_gate();
    let text = due(&h);
    let at = text.find("\nChanged since confirmed: 1:\n").expect(&text);
    let line = text[at..].lines().nth(2).unwrap();
    assert!(
        line.starts_with("<note ") && line.contains("gate.md"),
        "{text}"
    );
    assert!(!text.contains("still.md"), "{text}");
    let out = h.json(&["due", "--json"]);
    assert_eq!(out["changed_since"][0]["path"], "gate.md", "{out}");
    assert_eq!(out["changed_since"].as_array().unwrap().len(), 1, "{out}");
    let said = h.run(&["due"]);
    assert!(
        said.contains("Changed since confirmed:\ngate.md  "),
        "{said}"
    );
}

#[test]
fn search_says_confirmed_changed_since() {
    let h = changed_gate();
    let out = h.json(&["search", "gate", "--json"]);
    let hit = &out["hits"][0];
    assert_eq!(hit["path"], "gate.md", "{out}");
    assert_eq!(hit["confirmed"], today().as_str(), "{out}");
    assert_eq!(hit["changed_since_confirmed"], true, "{out}");
    let still = &h.json(&["search", "still", "--json"])["hits"][0];
    assert_eq!(still["confirmed"], today().as_str(), "{still}");
    assert_eq!(still["changed_since_confirmed"], false, "{still}");
    let (text, err) = Mcp::start(&h).text("search_my_brain", json!({ "query": "gate" }));
    assert!(!err, "{text}");
    assert!(
        text.contains(&format!(
            " confirmed=\"{}\" changed_since_confirmed=\"true\"",
            today()
        )),
        "{text}"
    );
    let said = h.run(&["search", "gate"]);
    assert!(
        said.contains(&format!(", confirmed {}, changed since)", today())),
        "{said}"
    );
    let said = h.run(&["search", "still"]);
    assert!(
        said.contains(&format!(", confirmed {})", today())),
        "{said}"
    );
}

#[test]
fn search_shows_status_and_day() {
    let h = built(&[
        (
            "fence.md",
            "---\nstatus: done\n---\nthe fence quote\n".into(),
        ),
        (
            "gutter.md",
            "---\nstatus: open\n---\nthe gutter quote\n".into(),
        ),
        ("plain.md", "the shed quote\n".into()),
    ]);
    let day = today();
    let said = h.run(&["search", "fence"]);
    assert!(said.contains(&format!(", done {day})")), "{said}");
    let said = h.run(&["search", "gutter"]);
    assert!(said.contains(&format!(", open since {day})")), "{said}");
    let said = h.run(&["search", "shed"]);
    assert!(!said.contains("open") && !said.contains("done"), "{said}");
    let hit = &h.json(&["search", "gutter", "--json"])["hits"][0];
    assert_eq!(hit["status"], "open", "{hit}");
    assert_eq!(hit["status_at"], day.as_str(), "{hit}");
    let (text, _) = Mcp::start(&h).text("search_my_brain", json!({ "query": "fence" }));
    assert!(
        text.contains(&format!(" status=\"done\" status_at=\"{day}\"")),
        "{text}"
    );
    let (text, _) = Mcp::start(&h).text("search_my_brain", json!({ "query": "shed" }));
    assert!(!text.contains("status="), "{text}");
}

#[test]
fn show_prints_what_changed_since_the_confirmation() {
    let h = changed_gate();
    let said = h.run(&["show", "gate.md"]);
    let day = today();
    assert!(
        said.starts_with(&format!("brain: confirmed {day}, changed since:\n")),
        "{said}"
    );
    assert!(said.contains("--- as confirmed\n+++ now\n"), "{said}");
    assert!(said.contains("\n-is behind the mailbox\n"), "{said}");
    assert!(
        said.contains("\n+is under the brick by the shed\n"),
        "{said}"
    );
    assert!(said.ends_with("is under the brick by the shed\n"), "{said}");
    let said = h.run(&["show", "still.md"]);
    assert_eq!(
        said,
        format!("brain: confirmed {day}\n---\nowner: robin\n---\nthe still words\n")
    );
    h.put("open.md", "---\nstatus: open\n---\nx\n");
    h.run(&["index"]);
    let said = h.run(&["show", "open.md"]);
    assert_eq!(
        said,
        format!("brain: open, set {day}\n---\nstatus: open\n---\nx\n")
    );
}

#[test]
fn show_says_when_no_words_were_kept() {
    let h = changed_gate();
    rusqlite::Connection::open(h.store_db())
        .unwrap()
        .execute("DELETE FROM confirmed_words", [])
        .unwrap();
    let said = h.run(&["show", "gate.md"]);
    assert!(
        said.starts_with(&format!(
            "brain: confirmed {}; brain kept no copy of the words, confirm it again\n",
            today()
        )),
        "{said}"
    );
}

#[test]
fn a_closed_note_is_not_left_open() {
    let closed = note(1, OPEN).replace("owner: robin\n", "owner: robin\nstatus: done\n");
    let marked = note(1, OPEN).replace("owner: robin\n", "owner: robin\nstatus: open\n");
    let h = built(&[("closed.md", closed), ("marked.md", marked)]);
    let text = due(&h);
    assert!(!text.contains(HEADING), "{text}");
    assert!(!text.contains("closed.md"), "{text}");
    assert!(text.contains("\nOpen: 1:\n"), "{text}");
}

#[test]
fn an_open_capture_is_listed_open() {
    let h = built(&[]);
    let (said, err) = Mcp::start(&h).text(
        "capture",
        json!({ "text": "ring the roofer about the gutter", "title": "Roofer", "status": "open" }),
    );
    assert!(!err, "{said}");
    let text = due(&h);
    let at = text.find("\nOpen: 1:\n").expect(&text);
    let line = text[at..].lines().nth(2).unwrap();
    assert!(
        line.starts_with(&format!("set {}  <note ", today())),
        "{text}"
    );
    assert!(line.contains("Roofer"), "{text}");
    let out = h.json(&["due", "--json"]);
    assert_eq!(out["open_items"][0]["title"], "Roofer", "{out}");
    assert_eq!(out["open_items"][0]["status_at"], today().as_str(), "{out}");
}

#[test]
fn due_with_a_thousand_open_notes_fits() {
    let long = "&".repeat(300);
    let notes: Vec<(String, String)> = (0..1000)
        .map(|n| {
            let text = format!("---\ntitle: Open {long}\nowner: robin\nstatus: open\n---\nx\n");
            (format!("o{n:04}.md"), text)
        })
        .collect();
    let refs: Vec<(&str, &str)> = notes
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let text = due(&indexed(&refs));
    assert!(text.len() <= 9_500, "{}", text.len());
    assert!(text.contains("\nOpen: 1000:\n"), "{text}");
    assert!(text.contains(" more not listed"), "{text}");
}

#[test]
fn show_says_when_only_the_title_changed() {
    let h = built(&[("gate.md", "---\ntitle: Gate\n---\nthe gate code\n".into())]);
    confirm(&h, "gate.md");
    h.put("gate.md", "---\ntitle: The gate\n---\nthe gate code\n");
    h.run(&["index"]);
    let said = h.run(&["show", "gate.md"]);
    assert!(
        said.starts_with(&format!(
            "brain: confirmed {}, changed since:\nbrain: the title changed\n---\n",
            today()
        )),
        "{said}"
    );
}

/// `due` names a changed note by its title alone, so a confirm waits for a search to show its
/// words.
#[test]
fn a_note_due_lists_as_changed_is_confirmed_once_a_search_shows_it() {
    let h = changed_gate();
    let mut m = Mcp::start(&h);
    let (text, _) = m.text("due", json!({}));
    assert!(text.contains("\nChanged since confirmed: 1:"), "{text}");
    let (said, err) = m.text("confirm", json!({ "target": "gate.md" }));
    assert!(
        err && said.contains("search for it first so they see its words"),
        "{said}"
    );
    let (found, _) = m.text("search_my_brain", json!({ "query": "gate" }));
    assert!(found.contains("under the brick"), "{found}");
    let (said, err) = m.text("confirm", json!({ "target": "gate.md" }));
    assert!(!err, "{said}");
    let out = h.json(&["due", "--json"]);
    assert_eq!(out["changed_since"].as_array().unwrap().len(), 0, "{out}");
}

/// A due note whose words changed is listed once, marked on its due line.
#[test]
fn a_due_note_changed_since_confirmed_is_listed_once() {
    let h = changed_gate();
    rusqlite::Connection::open(h.store_db())
        .unwrap()
        .execute(
            "UPDATE notes SET review = '2020-01-01' WHERE path = 'gate.md'",
            [],
        )
        .unwrap();
    let text = due(&h);
    assert_eq!(text.matches("gate.md").count(), 1, "{text}");
    let line = text.lines().find(|l| l.contains("gate.md")).unwrap();
    assert!(
        line.starts_with("2020-01-01  <note ") && line.ends_with(" (changed since confirmed)"),
        "{text}"
    );
    assert!(!text.contains("Changed since confirmed"), "{text}");
}

/// `brain due` lists a due note whose words changed once too, in its text and its JSON.
#[test]
fn brain_due_lists_a_due_changed_note_once() {
    let h = changed_gate();
    rusqlite::Connection::open(h.store_db())
        .unwrap()
        .execute(
            "UPDATE notes SET review = '2020-01-01' WHERE path = 'gate.md'",
            [],
        )
        .unwrap();
    let text = h.run(&["due"]);
    assert_eq!(text.matches("gate.md").count(), 1, "{text}");
    assert!(
        text.lines()
            .any(|l| l.starts_with("2020-01-01  gate.md")
                && l.ends_with(" (changed since confirmed)")),
        "{text}"
    );
    assert!(!text.contains("Changed since confirmed"), "{text}");
    let out = h.json(&["due", "--json"]);
    assert_eq!(out["changed_since"].as_array().unwrap().len(), 0, "{out}");
    assert_eq!(out["due"][0]["changed_since"], true, "{out}");
}

/// A changed note due after the twenty listed is not on a due line, so it is listed as changed.
#[test]
fn a_changed_note_past_the_due_lines_is_listed_as_changed() {
    let h = changed_gate();
    for n in 1..=20 {
        h.put(
            &format!("n{n:02}.md"),
            "---\nowner: robin\n---\nother words\n",
        );
    }
    h.run(&["index"]);
    let store = rusqlite::Connection::open(h.store_db()).unwrap();
    store
        .execute(
            "UPDATE notes SET review = '2020-01-01' WHERE path != 'gate.md'",
            [],
        )
        .unwrap();
    store
        .execute(
            "UPDATE notes SET review = '2020-01-02' WHERE path = 'gate.md'",
            [],
        )
        .unwrap();
    let text = due(&h);
    assert!(text.contains("\n2 more not listed"), "{text}");
    let at = text.find("\nChanged since confirmed: 1:\n").expect(&text);
    assert!(
        text[at..].lines().nth(2).unwrap().contains("gate.md"),
        "{text}"
    );
    let said = h.run(&["due"]);
    assert!(said.contains("2 more not listed"), "{said}");
    assert!(
        said.contains("Changed since confirmed:\ngate.md  "),
        "{said}"
    );
    let out = h.json(&["due", "--json"]);
    assert_eq!(out["due"][21]["changed_since"], true, "{out}");
    assert_eq!(out["changed_since"].as_array().unwrap().len(), 0, "{out}");
}

/// The person put a skipped note away, so its going is nothing they need telling.
#[test]
fn a_skipped_note_is_not_named_as_lost() {
    let h = Home::new();
    h.init();
    let rel = h.run(&["add", "the old gate code", "--title", "Old gate"]);
    let archived = h.run(&["inbox", "skip", rel.trim()]);
    let archived = archived.trim().strip_prefix("archived: ").unwrap();
    std::fs::remove_file(h.vault.path().join(archived)).unwrap();
    h.run(&["index"]);
    h.run(&["index"]);
    assert_eq!(h.json(&["due", "--json"])["lost"], json!([]));
    assert!(!h.run(&["status"]).contains("lost track"));
}

/// A skipped note the person moves back out of the archive is theirs again, so its going is
/// named, whether or not a pass ran while it was archived.
#[test]
fn a_skipped_note_moved_back_is_named_as_lost() {
    for passes in [0, 2] {
        let h = Home::new();
        h.init();
        let rel = h.run(&["add", "the old gate code", "--title", "Old gate"]);
        let rel = rel.trim();
        let archived = h.run(&["inbox", "skip", rel]);
        let archived = archived.trim().strip_prefix("archived: ").unwrap();
        for _ in 0..passes {
            h.run(&["index"]);
        }
        std::fs::rename(h.vault.path().join(archived), h.vault.path().join(rel)).unwrap();
        h.run(&["index"]);
        std::fs::remove_file(h.vault.path().join(rel)).unwrap();
        h.run(&["index"]);
        h.run(&["index"]);
        let lost = h.json(&["due", "--json"])["lost"].clone();
        assert_eq!(lost[0]["path"], rel, "{passes}: {lost}");
    }
}

/// Two notes on one subject that disagree on its price, the newer `newer_ago` days old.
fn priced(h: &Home, newer_ago: i64) {
    h.put(
        "widget-price.md",
        &format!(
            "---\ntitle: Widget plan price list\ndate: {}\n---\nThe widget plan price is NZ$900 a month.\n",
            days_ago(newer_ago + 7)
        ),
    );
    h.put(
        "widget-price-change.md",
        &format!(
            "---\ntitle: Widget plan price\ndate: {}\n---\nThe widget plan price is NZ$1,200 a month.\n",
            days_ago(newer_ago)
        ),
    );
}

/// The supersessions rows brain proposed, as (from path, to path).
fn proposals(h: &Home) -> Vec<(String, String)> {
    let c = rusqlite::Connection::open(h.store_db()).unwrap();
    let mut st = c
        .prepare(
            "SELECT a.path, b.path FROM supersessions s
             JOIN notes a ON a.id = s.from_note JOIN notes b ON b.id = s.to_note
             WHERE s.\"by\" = 'proposal' AND s.state = 'proposed' ORDER BY 1, 2",
        )
        .unwrap();
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(|r| r.unwrap())
        .collect()
}

#[test]
fn brain_index_runs_the_proposal_pass() {
    let h = Home::new();
    h.init();
    priced(&h, 1);
    h.run(&["index"]);
    assert_eq!(
        proposals(&h),
        vec![(
            "widget-price-change.md".to_string(),
            "widget-price.md".to_string()
        )]
    );
}

const PROPOSALS: &str = "brain thinks the newer replaces the older; ask them, then link supersedes, or link with refuse.";

#[test]
fn due_lists_open_proposals() {
    let h = Home::new();
    h.init();
    priced(&h, 1);
    h.run(&["index"]);
    let (newer, older) = (days_ago(1), days_ago(8));
    let text = h.run(&["due"]);
    let line = format!(
        "{newer}  widget-price-change.md  Widget plan price replaces {older}  widget-price.md  Widget plan price list: NZ$900 then NZ$1,200"
    );
    assert!(text.contains(PROPOSALS), "{text}");
    assert!(text.contains(&line), "{text}");
    let mcp = due(&h);
    assert!(mcp.contains(PROPOSALS), "{mcp}");
    assert!(mcp.contains("NZ$900 then NZ$1,200"), "{mcp}");
    assert!(mcp.contains(&newer) && mcp.contains(&older), "{mcp}");
    assert!(mcp.contains("Widget plan price\""), "{mcp}");
    assert!(mcp.contains("Widget plan price list"), "{mcp}");
    let json = h.json(&["due", "--json"]);
    let p = &json["proposals"][0];
    assert_eq!(p["newer"]["path"], "widget-price-change.md");
    assert_eq!(p["older"]["path"], "widget-price.md");
    assert_eq!(p["newer_said"], newer.as_str());
    assert_eq!(p["older_said"], older.as_str());
    assert_eq!(p["older_values"], json!(["NZ$900"]));
    assert_eq!(p["newer_values"], json!(["NZ$1,200"]));
}

#[test]
fn due_lists_at_most_five_proposals() {
    let h = Home::new();
    h.init();
    for n in 0..8 {
        for (ago, price) in [(9, 900 + n), (2, 1200 + n)] {
            h.put(
                &format!("gizmo{n}-{ago}.md"),
                &format!(
                    "---\ntitle: Gizmo{n} plan price\ndate: {}\n---\nIt is NZ${price}.\n",
                    days_ago(ago)
                ),
            );
        }
    }
    h.run(&["index"]);
    assert_eq!(proposals(&h).len(), 8);
    let entries = |text: &str| text.matches(" then NZ$").count();
    let mcp = due(&h);
    assert_eq!(entries(&mcp), 5);
    assert!(mcp.contains("\n3 more not listed."), "{mcp}");
    let text = h.run(&["due"]);
    assert_eq!(entries(&text), 5);
    assert!(text.contains("3 more not listed: `brain due --all`"), "{text}");
    assert_eq!(entries(&h.run(&["due", "--all"])), 8);
    assert_eq!(
        h.json(&["due", "--json"])["proposals"]
            .as_array()
            .unwrap()
            .len(),
        8
    );
}

#[test]
fn a_proposal_with_a_gone_note_is_not_listed() {
    let h = Home::new();
    h.init();
    priced(&h, 1);
    h.run(&["index"]);
    let older = std::fs::read_to_string(h.vault.path().join("widget-price.md")).unwrap();
    std::fs::remove_file(h.vault.path().join("widget-price.md")).unwrap();
    h.run(&["index"]);
    assert_eq!(h.json(&["due", "--json"])["proposals"], json!([]));
    h.put("widget-price.md", &older);
    h.run(&["index"]);
    assert_eq!(
        h.json(&["due", "--json"])["proposals"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn due_lists_the_newest_proposals_first() {
    let h = Home::new();
    h.init();
    let pair = |name: &str, newer_ago: i64| {
        for (ago, price) in [(newer_ago + 7, 900), (newer_ago, 1200)] {
            h.put(
                &format!("{name}-{ago}.md"),
                &format!(
                    "---\ntitle: {name} plan price\ndate: {}\n---\nIt is NZ${price}.\n",
                    days_ago(ago)
                ),
            );
        }
        h.run(&["index"]);
    };
    // The older proposal is written last, so its row comes first by row alone.
    pair("Sprocket", 2);
    pair("Flange", 5);
    let json = h.json(&["due", "--json"]);
    assert_eq!(json["proposals"][0]["newer_said"], days_ago(2).as_str());
    assert_eq!(json["proposals"][1]["newer_said"], days_ago(5).as_str());
}

#[test]
fn refusing_a_proposal_takes_it_out_of_due() {
    let h = Home::new();
    h.init();
    priced(&h, 1);
    h.run(&["index"]);
    h.run(&[
        "link",
        "widget-price-change.md",
        "supersedes",
        "widget-price.md",
        "--refuse",
    ]);
    assert_eq!(proposals(&h), vec![]);
    assert_eq!(h.json(&["due", "--json"])["proposals"], json!([]));
}

#[test]
fn accepting_a_proposal_takes_it_out_of_due() {
    let h = Home::new();
    h.init();
    priced(&h, 1);
    h.run(&["index"]);
    h.run(&["link", "widget-price-change.md", "supersedes", "widget-price.md"]);
    assert_eq!(proposals(&h), vec![]);
    assert_eq!(h.json(&["due", "--json"])["proposals"], json!([]));
}

/// A row left from before an edit that made the two notes agree asks nothing.
#[test]
fn a_proposal_whose_notes_now_agree_is_not_listed() {
    let h = Home::new();
    h.init();
    for (name, ago) in [("old", 8), ("new", 1)] {
        h.put(
            &format!("{name}.md"),
            &format!(
                "---\ntitle: Widget plan price\ndate: {}\n---\nThe widget plan price is NZ$900 a month.\n",
                days_ago(ago)
            ),
        );
    }
    h.run(&["index"]);
    let c = rusqlite::Connection::open(h.store_db()).unwrap();
    c.execute(
        "INSERT INTO supersessions(from_note, to_note, kind, \"by\", state, at)
         SELECT a.id, b.id, 'supersedes', 'proposal', 'proposed', '2026-01-01T00:00:00Z'
         FROM notes a, notes b WHERE a.path = 'new.md' AND b.path = 'old.md'",
        [],
    )
    .unwrap();
    assert_eq!(proposals(&h).len(), 1);
    assert_eq!(h.json(&["due", "--json"])["proposals"], json!([]));
}
