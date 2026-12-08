//! "Still true": a person's word that a note holds, which is what gives it a review date.

use std::fs;
use std::path::PathBuf;

use serde_json::json;

use super::mcp::Mcp;
use super::{Home, changed_at, set_changed};

const NOTE: &str = "3-permanent/a.md";
const TEXT: &str = "---\nowner: robin\n---\negret nests\n";
const TODAY: &str = "2026-11-29T00:00:00Z";
/// A hundred days on.
const LATER: &str = "2027-03-09T00:00:00Z";

fn home(notes: &[(&str, &str)]) -> Home {
    let h = Home::new();
    h.init();
    for (rel, text) in notes {
        h.put(rel, text);
        set_changed(&h.vault.path().join(rel), "2026-01-01T12:00:00.5Z");
    }
    h.run(&["index"]);
    h
}

fn read(h: &Home, rel: &str) -> String {
    fs::read_to_string(h.vault.path().join(rel)).unwrap()
}

/// `confirm`'s reply and whether it is an error, from a server whose clock reads `now`, after a
/// search that shows the person the notes holding "egret".
fn confirm(h: &Home, now: &str, target: &str) -> (String, bool) {
    let mut m = Mcp::spawn(h, &[], &["--now", now]);
    m.text("search_my_brain", json!({"query": "egret"}));
    m.text("confirm", json!({ "target": target }))
}

fn confirmed(h: &Home, now: &str, target: &str) -> String {
    let (said, failed) = confirm(h, now, target);
    assert!(!failed, "{said}");
    said
}

/// What the record holds for `rel`: review, confirmed and owner.
fn record(h: &Home, rel: &str) -> (Option<String>, Option<String>, Option<String>) {
    rusqlite::Connection::open(h.store_db())
        .unwrap()
        .query_row(
            "SELECT review, confirmed, owner FROM notes WHERE path = ?1 AND here = 1",
            [rel],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap()
}

fn settings(h: &Home, table: &str) {
    let path = h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    fs::write(&path, format!("{config}\n{table}\n")).unwrap();
}

#[test]
fn confirm_gives_a_note_its_review_date() {
    let h = home(&[(NOTE, TEXT)]);
    let said = confirmed(&h, TODAY, NOTE);
    assert!(said.starts_with("Confirmed: "), "{said}");
    assert!(
        said.contains("The file is unchanged. brain asks again on 2027-02-27"),
        "{said}"
    );
    assert_eq!(read(&h, NOTE), TEXT);
    let (review, confirmed, owner) = record(&h, NOTE);
    assert_eq!(review.as_deref(), Some("2027-02-27"));
    assert_eq!(confirmed.as_deref(), Some("2026-11-29"));
    assert_eq!(owner.as_deref(), Some("robin"));
}

#[test]
fn confirm_writes_no_file() {
    let h = home(&[(NOTE, TEXT)]);
    let at = changed_at(&h.vault.path().join(NOTE));
    confirmed(&h, TODAY, NOTE);
    assert_eq!(read(&h, NOTE), TEXT);
    assert_eq!(changed_at(&h.vault.path().join(NOTE)), at);
}

/// The record takes each confirm, though the file never changes.
#[test]
fn confirm_twice_is_indexed_twice() {
    let h = home(&[(NOTE, TEXT)]);
    confirmed(&h, TODAY, NOTE);
    assert_eq!(record(&h, NOTE).0.as_deref(), Some("2027-02-27"));
    confirmed(&h, LATER, NOTE);
    assert_eq!(record(&h, NOTE).0.as_deref(), Some("2027-06-07"));
}

#[test]
fn confirm_touches_one_note() {
    let h = home(&[(NOTE, TEXT), ("3-permanent/b.md", TEXT)]);
    confirmed(&h, TODAY, NOTE);
    assert_eq!(
        record(&h, "3-permanent/b.md"),
        (None, None, Some("robin".into()))
    );
}

/// A note with no frontmatter or no owner is the person's, and becomes theirs by name.
#[test]
fn confirm_takes_a_bare_note() {
    let h = home(&[(NOTE, "egret nests\n")]);
    confirmed(&h, TODAY, NOTE);
    assert_eq!(read(&h, NOTE), "egret nests\n");
    assert_eq!(record(&h, NOTE).2.as_deref(), Some("robin"));
}

#[test]
fn confirm_refuses_what_is_not_the_persons_to_confirm() {
    let notes = [
        ("3-permanent/theirs.md", "---\nowner: sam\n---\negret\n"),
        ("0-inbox/captured.md", TEXT),
        ("private/kept-apart.md", TEXT),
        ("3-permanent/unclosed.md", "---\nowner: robin\negret\n"),
    ];
    let h = home(&notes);
    for (rel, _) in notes {
        let held = read(&h, rel);
        let (said, failed) = confirm(&h, TODAY, rel);
        assert!(failed, "{rel}: {said}");
        assert_eq!(read(&h, rel), held, "{rel}");
    }
    let (said, failed) = confirm(&h, TODAY, "3-permanent/none.md");
    assert!(failed && said.contains("no note is"), "{said}");
}

/// A followed memory, copied and indexed.
fn followed() -> (Home, tempfile::TempDir, PathBuf) {
    let h = Home::new();
    h.init();
    let projects = tempfile::tempdir().unwrap();
    let source = projects.path().join("-proj/memory/one.md");
    fs::create_dir_all(source.parent().unwrap()).unwrap();
    remember(&source, "egret nests");
    h.run(&["memory", "follow", projects.path().to_str().unwrap()]);
    (h, projects, source)
}

fn remember(source: &std::path::Path, words: &str) {
    fs::write(
        source,
        format!("---\nname: one\ndescription: {words}\ntype: project\n---\n"),
    )
    .unwrap();
}

const COPY: &str = "working-memory/-proj/one.md";

#[test]
fn a_confirmed_copy_still_follows_its_source() {
    let (h, _projects, source) = followed();
    confirmed(&h, TODAY, COPY);
    let out = h.run(&["memory", "run"]);
    assert!(out.contains("0 updated") && out.contains("0 kept"), "{out}");
    remember(&source, "egret moved");
    let out = h.run(&["memory", "run"]);
    assert!(out.contains("1 updated") && out.contains("0 kept"), "{out}");
    assert!(!read(&h, COPY).contains("review:"));
    assert_eq!(record(&h, COPY).1.as_deref(), Some("2026-11-29"));
    h.run(&["index"]);
    let out = h.json(&["--now", TODAY, "due", "--json"]);
    assert_eq!(out["changed_since"][0]["path"], COPY, "{out}");
}

/// What a confirm sets is what `due` reads: the note comes due on the day it was given.
#[test]
fn due_takes_the_review_a_confirm_set() {
    let h = home(&[(NOTE, TEXT)]);
    confirmed(&h, TODAY, NOTE);
    let (said, failed) = Mcp::spawn(&h, &[], &["--now", TODAY]).text("due", json!({}));
    assert!(
        !failed && said.starts_with("Nothing of theirs is due."),
        "{said}"
    );
    let (said, failed) = Mcp::spawn(&h, &[], &["--now", LATER]).text("due", json!({}));
    assert!(
        !failed && said.starts_with("Due for review: 1 now"),
        "{said}"
    );
    assert!(said.contains(NOTE), "{said}");
}

/// Clearing the dates old imports wrote leaves a date a person confirmed, whatever days are named.
#[test]
fn clearing_leaves_a_confirmed_note_alone() {
    let h = Home::new();
    h.init();
    settings(&h, "[review]\ndays = 30");
    let source = tempfile::tempdir().unwrap();
    fs::write(source.path().join("a.md"), "egret nests\n").unwrap();
    h.run(&[
        "import",
        "learning-loop",
        "--from",
        source.path().to_str().unwrap(),
        "--no-ll-config",
    ]);
    h.run(&["index"]);
    // A date an import could have written, put into the note as an import does.
    let review = "review: 2026-12-29\n";
    let text = read(&h, "a.md");
    let text = match text.strip_prefix("---\n") {
        Some(rest) => format!("---\n{review}{rest}"),
        None => format!("---\n{review}---\n{text}"),
    };
    h.put("a.md", &text);
    h.run(&["index"]);
    let held = read(&h, "a.md");
    confirmed(&h, TODAY, "a.md");
    assert_eq!(read(&h, "a.md"), held);
    assert_eq!(record(&h, "a.md").0.as_deref(), Some("2026-12-29"));
    // Every day an import could have run to have written that date.
    let day: jiff::civil::Date = "2026-12-29".parse().unwrap();
    let days: Vec<String> = (1..=90)
        .map(|back| {
            day.checked_sub(jiff::Span::new().days(back))
                .unwrap()
                .to_string()
        })
        .collect();
    let mut args = vec![
        "--now",
        "2027-04-01T00:00:00Z",
        "import",
        "clear-review-dates",
        "--apply",
    ];
    for day in &days {
        args.extend(["--imported-on", day]);
    }
    h.run(&args);
    assert_eq!(read(&h, "a.md"), held);
    assert_eq!(record(&h, "a.md").0.as_deref(), Some("2026-12-29"));
}

#[test]
fn review_days_is_read_and_held_in_bounds() {
    let h = home(&[(NOTE, TEXT)]);
    settings(&h, "[review]\ndays = 14");
    let said = confirmed(&h, TODAY, NOTE);
    assert!(said.contains("2026-12-13"), "{said}");
    let mut m = Mcp::spawn(&h, &[], &["--now", TODAY]);
    let (said, _) = m.text("capture", json!({"text": "heron", "title": "heron"}));
    assert!(said.contains("0-inbox/heron.md"), "{said}");
    assert!(read(&h, "0-inbox/heron.md").contains("review: 2026-12-13\n"));
    let path = h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    fs::write(&path, config.replace("days = 14", "days = 2")).unwrap();
    let status = h.run(&["status"]);
    assert!(
        status.contains("[review] days = 2 is outside 7 to 365; brain uses 7"),
        "{status}"
    );
    h.run(&["setup", "--review-days", "30"]);
    h.run(&["setup"]);
    let config = fs::read_to_string(&path).unwrap();
    assert!(config.contains("days = 30"), "{config}");
}

/// Whoever a note says it belongs to, in whatever shape, it is not replaced.
#[test]
fn confirm_never_replaces_an_owner_it_cannot_read() {
    let notes = [
        ("3-permanent/list.md", "---\nowner:\n  - sam\n---\negret\n"),
        ("3-permanent/flow.md", "---\nowner: [sam]\n---\negret\n"),
        ("3-permanent/linked.md", "---\nowner: [[Sam]]\n---\negret\n"),
        (
            "3-permanent/under.md",
            "---\nmeta:\n  owner: sam\n---\negret\n",
        ),
    ];
    let h = home(&notes);
    for (rel, _) in notes {
        let held = read(&h, rel);
        let (said, failed) = confirm(&h, TODAY, rel);
        assert!(failed, "{rel}: {said}");
        assert_eq!(read(&h, rel), held, "{rel}");
    }
}

#[test]
fn confirm_refuses_a_withheld_stub() {
    let (h, _projects, source) = followed();
    let key = "q7".repeat(6);
    remember(&source, &format!("password: {key}"));
    h.run(&["memory", "run"]);
    let stub = read(&h, COPY);
    let (said, failed) = confirm(&h, TODAY, COPY);
    assert!(failed, "{said}");
    assert_eq!(read(&h, COPY), stub);
}

/// A name in quotes is the same name, brain's own included: it quotes one YAML would read as
/// something else.
#[test]
fn a_quoted_owner_is_the_same_person() {
    let notes = [
        (
            "3-permanent/double.md",
            "---\nowner: \"robin\"\n---\negret\n",
        ),
        ("3-permanent/single.md", "---\nowner: 'robin'\n---\negret\n"),
    ];
    let h = home(&notes);
    for (rel, _) in notes {
        confirmed(&h, TODAY, rel);
        h.run(&["index"]);
        confirmed(&h, LATER, rel);
    }
}

#[test]
fn an_owner_of_nothing_is_nobody() {
    let notes = [
        ("3-permanent/null.md", "---\nowner: null\n---\negret\n"),
        ("3-permanent/tilde.md", "---\nowner: ~\n---\negret\n"),
        ("3-permanent/empty.md", "---\nowner: \"\"\n---\negret\n"),
    ];
    let h = home(&notes);
    for (rel, _) in notes {
        confirmed(&h, TODAY, rel);
        assert_eq!(record(&h, rel).2.as_deref(), Some("robin"), "{rel}");
    }
}

#[test]
fn an_owner_past_a_blank_or_comment_line_is_still_an_owner() {
    let notes = [
        ("3-permanent/gap.md", "---\nowner:\n\n  - sam\n---\negret\n"),
        (
            "3-permanent/comment.md",
            "---\nowner:\n# theirs\n  - sam\n---\negret\n",
        ),
        ("3-permanent/word.md", "---\nowner:\n\n  sam\n---\negret\n"),
    ];
    let h = home(&notes);
    for (rel, _) in notes {
        let held = read(&h, rel);
        let (said, failed) = confirm(&h, TODAY, rel);
        assert!(failed, "{rel}: {said}");
        assert_eq!(read(&h, rel), held, "{rel}");
    }
}

#[test]
fn a_room_post_is_refused_however_its_folder_is_written() {
    let rel = "Rooms/squads/post.md";
    let h = home(&[(rel, TEXT)]);
    let held = read(&h, rel);
    let (said, failed) = confirm(&h, TODAY, rel);
    assert!(failed && said.contains("post"), "{said}");
    assert_eq!(read(&h, rel), held);
}

/// A pass holds the writer lock after reading a note whose review line the person has since
/// edited; the confirm waits for it and reads what it wrote, and the confirm's values stand.
#[test]
fn a_pass_already_reading_keeps_what_a_confirm_set() {
    let h = home(&[(NOTE, "---\nreview: 2026-01-01\n---\negret nests\n")]);
    let gate = h.home.path().join("gate");
    fs::write(&gate, "").unwrap();
    let waiting = gate.with_extension("waiting");
    h.put(NOTE, "---\nreview: 2026-02-02\n\n---\negret nests\n");
    let mut pass = h
        .command()
        .arg("index")
        .env("BRAIN_TEST_PASS_GATE", &gate)
        .spawn()
        .unwrap();
    let started = std::time::Instant::now();
    while !waiting.exists() {
        assert!(started.elapsed().as_secs() < 60, "the pass never held");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let (said, failed) = std::thread::scope(|s| {
        let sent = s.spawn(|| confirm(&h, TODAY, NOTE));
        std::thread::sleep(std::time::Duration::from_millis(300));
        fs::remove_file(&waiting).unwrap();
        sent.join().unwrap()
    });
    assert!(pass.wait().unwrap().success());
    assert!(!failed, "{said}");
    h.run(&["index"]);
    let (review, confirmed, _) = record(&h, NOTE);
    assert_eq!(review.as_deref(), Some("2027-02-27"));
    assert_eq!(confirmed.as_deref(), Some("2026-11-29"));
}

#[test]
fn confirm_refuses_words_changed_since_they_were_shown() {
    let h = home(&[(NOTE, TEXT)]);
    let mut m = Mcp::spawn(&h, &[], &["--now", TODAY]);
    let (found, _) = m.text("search_my_brain", json!({"query": "egret"}));
    assert!(found.contains(NOTE), "{found}");
    h.put(NOTE, "---\nowner: robin\n---\negret nests no more\n");
    h.run(&["index"]);
    let (said, failed) = m.text("confirm", json!({"target": NOTE}));
    assert!(
        failed && said.contains("has changed since brain showed it to you"),
        "{said}"
    );
    assert_eq!(record(&h, NOTE).1, None);
}

#[test]
fn a_second_confirm_on_one_day_takes_the_new_words() {
    let h = home(&[(NOTE, TEXT)]);
    confirmed(&h, TODAY, NOTE);
    h.put(NOTE, "---\nowner: robin\n---\negret nests in reeds\n");
    h.run(&["index"]);
    confirmed(&h, TODAY, NOTE);
    let held: String = rusqlite::Connection::open(h.store_db())
        .unwrap()
        .query_row(
            "SELECT body FROM confirmed_words WHERE note = (SELECT id FROM notes WHERE path = ?1)",
            [NOTE],
            |r| r.get(0),
        )
        .unwrap();
    assert!(held.contains("in reeds"), "{held}");
}

/// Edited a moment ago, with nothing indexing: the confirm reads the note first, so it finds
/// words the search did not show, and the next search shows them.
#[test]
fn confirm_with_no_daemon_reads_the_note_first() {
    let h = home(&[(NOTE, TEXT)]);
    h.put(NOTE, "---\nowner: robin\n---\negret nests in reeds\n");
    let (said, failed) = confirm(&h, TODAY, NOTE);
    assert!(
        failed && said.contains("has changed since brain showed it"),
        "{said}"
    );
    assert_eq!(record(&h, NOTE).1, None);
    confirmed(&h, TODAY, NOTE);
    let held: String = rusqlite::Connection::open(h.store_db())
        .unwrap()
        .query_row(
            "SELECT body FROM confirmed_words WHERE note = (SELECT id FROM notes WHERE path = ?1)",
            [NOTE],
            |r| r.get(0),
        )
        .unwrap();
    assert!(held.contains("in reeds"), "{held}");
}

#[test]
fn confirm_refuses_words_brain_has_not_read() {
    let h = home(&[(NOTE, TEXT)]);
    h.put(NOTE, "---\nowner: robin\n---\negret nests in reeds\n");
    let _held = brain_platform::fs::Lock::try_acquire(
        &h.home
            .path()
            .join("data")
            .join(brain_index::files::WRITER_LOCK),
    )
    .unwrap()
    .unwrap();
    let mut m = Mcp::spawn(&h, &[("BRAIN_TEST_SAVE_WAIT_MS", "50")], &["--now", TODAY]);
    let (said, failed) = m.text("confirm", json!({"target": NOTE}));
    assert!(
        failed && said.contains("has not read the latest changes to"),
        "{said}"
    );
    assert_eq!(record(&h, NOTE).1, None);
}

#[test]
fn a_note_whose_record_names_another_owner_is_refused() {
    let h = home(&[(NOTE, "egret nests\n")]);
    rusqlite::Connection::open(h.store_db())
        .unwrap()
        .execute("UPDATE notes SET owner = 'sam' WHERE path = ?1", [NOTE])
        .unwrap();
    let (said, failed) = confirm(&h, TODAY, NOTE);
    assert!(failed, "{said}");
    assert_eq!(record(&h, NOTE).1, None);
}

#[test]
fn a_command_refuses_another_vaults_index() {
    let h = home(&[(NOTE, TEXT)]);
    let mut m = Mcp::spawn(&h, &[], &["--now", TODAY]);
    m.text("search_my_brain", json!({"query": "egret"}));
    let other = tempfile::tempdir().unwrap();
    fs::create_dir_all(other.path().join("3-permanent")).unwrap();
    fs::write(other.path().join(NOTE), TEXT).unwrap();
    let path = h.home.path().join("config/config.toml");
    let mut config: toml::Table = fs::read_to_string(&path).unwrap().parse().unwrap();
    config.insert(
        "vault".into(),
        other.path().to_str().unwrap().to_string().into(),
    );
    fs::write(&path, config.to_string()).unwrap();
    let (said, failed) = m.text("confirm", json!({ "target": NOTE }));
    assert!(failed, "{said}");
    assert_eq!(record(&h, NOTE).1, None);
}

/// Step 3 shows a note's words and asks about them, so the confirm that follows checks them.
#[test]
fn the_tutorial_checks_the_words_it_showed() {
    let h = home(&[(NOTE, TEXT)]);
    let mut m = Mcp::spawn(&h, &[], &["--now", TODAY]);
    let (step, _) = m.text("tutorial", json!({"step": 3}));
    assert!(step.contains("is this still true"), "{step}");
    h.put(NOTE, "---\nowner: robin\n---\negret nests no more\n");
    h.run(&["index"]);
    let (said, failed) = m.text("confirm", json!({"target": NOTE}));
    assert!(
        failed && said.contains("has changed since brain showed it"),
        "{said}"
    );
}

/// A note no reply in this session showed with its words is one the person has not seen.
#[test]
fn confirm_refuses_a_note_nothing_showed() {
    let h = home(&[(NOTE, TEXT)]);
    let mut m = Mcp::spawn(&h, &[], &["--now", TODAY]);
    let (said, failed) = m.text("confirm", json!({"target": NOTE}));
    assert!(
        failed && said.contains("search for it first so they see its words"),
        "{said}"
    );
    assert_eq!(record(&h, NOTE).1, None);
}

/// A hit a search reply had no room for was never shown with its words.
#[test]
fn confirm_refuses_a_hit_the_search_left_out() {
    let body = format!(
        "---\nowner: robin\n---\negret nests {}\n",
        "reeds ".repeat(800)
    );
    let long = format!("3-permanent/{0}/{0}.md", "&".repeat(200));
    let mut notes: Vec<(String, &str)> = (0..19)
        .map(|n| (format!("3-permanent/n{n}.md"), body.as_str()))
        .collect();
    notes.push((long.clone(), body.as_str()));
    let refs: Vec<(&str, &str)> = notes.iter().map(|(p, t)| (p.as_str(), *t)).collect();
    let h = home(&refs);
    let mut m = Mcp::spawn(&h, &[], &["--now", TODAY]);
    let (found, _) = m.text("search_my_brain", json!({"query": "egret", "limit": 20}));
    assert!(found.contains("1 more not shown"), "{found}");
    assert!(!found.contains("&amp;&amp;&amp;"), "{found}");
    let (said, failed) = m.text("confirm", json!({ "target": long }));
    // The path alone fills an error's room, so only the refusal's start is said.
    assert!(failed && said.contains("brain has not shown"), "{said}");
    assert_eq!(record(&h, &long).1, None);
}

/// A record that cannot be read is not an empty one: nothing is cleared on its say-so.
#[test]
fn clearing_stops_when_the_record_cannot_be_read() {
    let h = Home::new();
    h.init();
    let source = tempfile::tempdir().unwrap();
    fs::write(source.path().join("a.md"), "egret nests\n").unwrap();
    h.run(&[
        "import",
        "learning-loop",
        "--from",
        source.path().to_str().unwrap(),
        "--no-ll-config",
    ]);
    h.run(&["index"]);
    let held = read(&h, "a.md");
    fs::remove_file(h.store_db()).unwrap();
    fs::create_dir(h.store_db()).unwrap();
    let out = h
        .brain()
        .args([
            "import",
            "clear-review-dates",
            "--apply",
            "--imported-on",
            "2026-11-01",
        ])
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{said}");
    assert!(said.contains("store.db"), "{said}");
    assert_eq!(read(&h, "a.md"), held);
}

/// The words shown are checked whatever way the confirm names the note.
#[test]
fn a_note_named_by_its_id_is_checked_like_one_named_by_its_path() {
    let h = home(&[(NOTE, TEXT)]);
    let mut m = Mcp::spawn(&h, &[], &["--now", TODAY]);
    let (found, _) = m.text("search_my_brain", json!({"query": "egret"}));
    assert!(found.contains(NOTE), "{found}");
    let id: String = rusqlite::Connection::open(h.store_db())
        .unwrap()
        .query_row("SELECT id FROM notes WHERE path = ?1", [NOTE], |r| r.get(0))
        .unwrap();
    h.put(NOTE, "---\nowner: robin\n---\negret nests no more\n");
    h.run(&["index"]);
    let (said, failed) = m.text("confirm", json!({"target": id}));
    assert!(
        failed && said.contains("has changed since brain showed it"),
        "{said}"
    );
}
