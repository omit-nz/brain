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

/// Owner rooms whose last run did not end done.
mod owners {
    use std::fs;
    use std::path::PathBuf;

    use serde_json::Value;

    use super::super::owners::{seed_owner, turn_owners_on};
    use super::*;

    fn home() -> Home {
        let h = indexed(&[]);
        turn_owners_on(&h);
        h
    }

    fn data(h: &Home) -> PathBuf {
        h.home.path().join("data")
    }

    /// A run of `room` that ended `how` `secs` ago, kept in `kept` when given.
    fn ran(h: &Home, room: &str, how: &str, secs: i64, kept: Option<&str>) {
        brain_index::activity::Activity::open(&data(h).join("activity.db")).unwrap();
        let db = rusqlite::Connection::open(data(h).join("activity.db")).unwrap();
        let at = jiff::Timestamp::from_second(SystemClock.now().as_second() - secs).unwrap();
        db.execute(
            "INSERT INTO runs(room, started, ended, how, listed, kept) VALUES (?1, ?2, ?2, ?3, 'x', ?4)",
            rusqlite::params![room, at.to_string(), how, kept],
        )
        .unwrap();
    }

    fn command(h: &Home) -> String {
        h.run(&["due"])
    }

    fn json(h: &Home) -> Value {
        serde_json::from_str(&h.run(&["due", "--json"])).unwrap()
    }

    fn line(text: &str, start: &str) -> String {
        text.lines()
            .find(|l| l.starts_with(start))
            .unwrap_or_else(|| panic!("no line starting {start:?} in:\n{text}"))
            .to_string()
    }

    #[test]
    fn due_lists_an_owner_whose_last_run_failed_until_one_ends_done() {
        let h = home();
        seed_owner(&h, "app", "builder", "builder");
        ran(&h, "app", "failed", 60, None);
        let log = data(&h).join("owners").join("app.log");
        for said in [due(&h), command(&h)] {
            let l = line(&said, "Owner of app: last run failed at ");
            let end = if cfg!(unix) {
                "."
            } else {
                "; declare the owner again."
            };
            assert!(l.ends_with(&format!("; see {}{end}", log.display())), "{l}");
        }
        assert_eq!(json(&h)["owners"][0]["room"], "app");
        // A run going now is not one that ended.
        ran(&h, "app", "running", 30, None);
        assert!(!due(&h).contains("Owner of app"));
        ran(&h, "app", "done", 10, None);
        assert!(!due(&h).contains("Owner of app"));
        assert!(!command(&h).contains("Owner of app"));
        assert_eq!(json(&h)["owners"], json!([]));
    }

    #[test]
    fn due_lists_a_run_that_left_posts_unseen() {
        let h = home();
        seed_owner(&h, "app", "builder", "builder");
        ran(&h, "app", "unseen", 60, None);
        line(&due(&h), "Owner of app: last run left posts unseen at ");
        for (how, said) in [
            ("timed_out", "timed out"),
            ("over_day", "over the day's limit"),
            ("blocked", "blocked"),
        ] {
            ran(&h, "app", how, 30, None);
            line(&due(&h), &format!("Owner of app: last run {said} at "));
        }
    }

    #[test]
    fn due_lists_a_branch_that_could_not_be_brought_back() {
        let h = home();
        seed_owner(&h, "app", "builder", "builder");
        let copy = data(&h).join("owners/trees/app/0123456789abcdef");
        ran(&h, "app", "done", 60, Some(&copy.display().to_string()));
        let want = format!(
            "Owner of app: could not bring back owner/app; its commits are in {}.",
            copy.display()
        );
        for said in [due(&h), command(&h)] {
            assert!(said.lines().any(|l| l == want), "{said}");
            assert!(!said.contains("last run"), "{said}");
        }
        assert_eq!(json(&h)["owners"][0]["line"], want.as_str());
        // A run both blocked and kept says both.
        ran(&h, "app", "blocked", 30, Some(&copy.display().to_string()));
        let said = due(&h);
        assert!(said.lines().any(|l| l == want), "{said}");
        line(&said, "Owner of app: last run blocked at ");
    }

    #[test]
    fn a_removed_owners_kept_copy_stays_in_due() {
        let h = home();
        let copy = data(&h).join("owners/trees/old/0123456789abcdef");
        fs::create_dir_all(copy.join("sub")).unwrap();
        fs::write(copy.join("a"), vec![0u8; 3000]).unwrap();
        fs::write(copy.join("sub/b"), vec![0u8; 3000]).unwrap();
        ran(&h, "old", "done", 60, Some(&copy.display().to_string()));
        // The size is the one the run recorded when it kept the copy: due never walks the copy,
        // which a build can fill with more files than a session start has time to count.
        let db = rusqlite::Connection::open(data(&h).join("activity.db")).unwrap();
        db.execute("UPDATE runs SET kept_bytes = 6000 WHERE room = 'old'", [])
            .unwrap();
        fs::write(copy.join("sub/built"), vec![0u8; 3 << 20]).unwrap();
        let want = format!(
            "Removed owner of old left commits in {} (6 KB).",
            copy.display()
        );
        for said in [due(&h), command(&h)] {
            assert!(said.lines().any(|l| l == want), "{said}");
        }
        // A removed owner's run that kept nothing, or whose copy is gone, is not listed.
        ran(&h, "gone", "failed", 60, None);
        ran(&h, "moved", "done", 60, Some("/no/such/copy"));
        let said = due(&h);
        assert!(!said.contains("of gone"), "{said}");
        assert!(!said.contains("of moved"), "{said}");
    }

    #[test]
    fn a_removed_owners_room_leaves_due() {
        let h = home();
        seed_owner(&h, "app", "builder", "builder");
        ran(&h, "app", "failed", 60, None);
        line(&due(&h), "Owner of app: last run failed at ");
        let store = brain_index::store::Store::open(&data(&h)).unwrap();
        assert!(store.remove_owner("app").unwrap());
        assert!(!due(&h).contains("app"));
        assert!(!command(&h).contains("app"));
    }

    #[test]
    fn due_says_declare_again_when_the_program_is_gone() {
        let h = home();
        let store = brain_index::store::Store::open(&data(&h)).unwrap();
        store
            .set_owner(&brain_index::owners::Owner {
                room: "app".into(),
                reader: "builder".into(),
                name_key: "builder".into(),
                folder: PathBuf::from("/work/app"),
                repo: PathBuf::from("/work/app/.git"),
                start: vec!["/no/such/agent".into()],
                env: Default::default(),
                declared: "2026-12-11T08:00:00Z".parse().unwrap(),
            })
            .unwrap();
        ran(&h, "app", "failed", 60, None);
        let l = line(&due(&h), "Owner of app: last run failed at ");
        assert!(l.ends_with("; declare the owner again."), "{l}");
        // A program still there gets no such end; brain finds no program off unix.
        if cfg!(unix) {
            seed_owner(&h, "site", "keeper", "keeper");
            ran(&h, "site", "failed", 60, None);
            let l = line(&due(&h), "Owner of site: last run failed at ");
            assert!(!l.contains("declare"), "{l}");
        }
    }
}
