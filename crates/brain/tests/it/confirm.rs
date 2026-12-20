//! "Still true": a person's word that a note holds, which is what gives it a review date.

use std::fs;
use std::path::PathBuf;

use brain_index::files;
use serde_json::json;

use super::mcp::Mcp;
use super::{Home, changed_at, set_changed};

const NOTE: &str = "3-permanent/a.md";
const TEXT: &str = "---\nowner: riley\n---\negret nests\n";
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

/// `confirm`'s reply and whether it is an error, from a server whose clock reads `now`.
fn confirm(h: &Home, now: &str, target: &str) -> (String, bool) {
    let mut m = Mcp::spawn(h, &[], &["--now", now]);
    m.text("confirm", json!({ "target": target }))
}

fn confirmed(h: &Home, now: &str, target: &str) -> String {
    let (said, failed) = confirm(h, now, target);
    assert!(!failed, "{said}");
    said
}

/// The review date the index holds for `rel`.
fn indexed_review(h: &Home, rel: &str) -> Option<String> {
    rusqlite::Connection::open(h.index_db())
        .unwrap()
        .query_row("SELECT review FROM notes WHERE path = ?1", [rel], |r| {
            r.get(0)
        })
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
    let at = changed_at(&h.vault.path().join(NOTE));
    let said = confirmed(&h, TODAY, NOTE);
    assert!(said.starts_with("Confirmed: "), "{said}");
    assert!(said.contains("brain asks again on 2027-02-27"), "{said}");
    let after = read(&h, NOTE);
    assert!(after.contains("confirmed: 2026-11-29\n"), "{after}");
    assert!(after.contains("review: 2027-02-27\n"), "{after}");
    assert!(after.ends_with("---\negret nests\n"), "{after}");
    assert_eq!(changed_at(&h.vault.path().join(NOTE)), at);
    h.run(&["index"]);
    let mut m = Mcp::spawn(&h, &[], &["--now", TODAY]);
    let (due, _) = m.text("due", json!({"within_days": 365}));
    assert!(due.contains(NOTE), "{due}");
}

/// The second time the file is the size it was, so only its time can tell the index.
#[test]
fn confirm_twice_is_indexed_twice() {
    let h = home(&[(NOTE, TEXT)]);
    confirmed(&h, TODAY, NOTE);
    h.run(&["index"]);
    assert_eq!(indexed_review(&h, NOTE).as_deref(), Some("2027-02-27"));
    let size = read(&h, NOTE).len();
    confirmed(&h, LATER, NOTE);
    assert_eq!(read(&h, NOTE).len(), size);
    h.run(&["index"]);
    assert_eq!(indexed_review(&h, NOTE).as_deref(), Some("2027-06-07"));
}

#[test]
fn confirm_touches_one_note() {
    let h = home(&[(NOTE, TEXT), ("3-permanent/b.md", TEXT)]);
    let other = read(&h, "3-permanent/b.md");
    confirmed(&h, TODAY, NOTE);
    assert_eq!(read(&h, "3-permanent/b.md"), other);
}

/// A note with no frontmatter or no owner is the person's, and becomes theirs by name.
#[test]
fn confirm_takes_a_bare_note() {
    let h = home(&[(NOTE, "egret nests\n")]);
    confirmed(&h, TODAY, NOTE);
    let after = read(&h, NOTE);
    assert!(after.contains("owner: riley\n"), "{after}");
    assert!(after.ends_with("---\negret nests\n"), "{after}");
}

#[test]
fn confirm_refuses_what_is_not_the_persons_to_confirm() {
    let notes = [
        ("3-permanent/theirs.md", "---\nowner: sam\n---\negret\n"),
        ("0-inbox/captured.md", TEXT),
        ("private/kept-apart.md", TEXT),
        ("3-permanent/unclosed.md", "---\nowner: riley\negret\n"),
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
    h.person(&["memory", "follow", projects.path().to_str().unwrap()]);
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
    let out = h.person(&["memory", "run"]);
    assert!(out.contains("0 updated") && out.contains("0 kept"), "{out}");
    remember(&source, "egret moved");
    let out = h.person(&["memory", "run"]);
    assert!(out.contains("1 updated") && out.contains("0 kept"), "{out}");
    let after = read(&h, COPY);
    assert!(!after.contains("review:"), "{after}");
}

#[cfg(unix)]
#[test]
fn a_refused_confirm_says_so_and_still_follows() {
    use std::os::unix::fs::PermissionsExt;
    let (h, _projects, source) = followed();
    let folder = h.vault.path().join("working-memory/-proj");
    let held = read(&h, COPY);
    let allow = |mode: u32| {
        fs::set_permissions(&folder, fs::Permissions::from_mode(mode)).unwrap();
    };
    allow(0o500);
    let (said, failed) = confirm(&h, TODAY, COPY);
    allow(0o700);
    assert!(failed && said.contains(COPY), "{said}");
    assert_eq!(read(&h, COPY), held);
    confirmed(&h, LATER, COPY);
    remember(&source, "egret moved");
    let out = h.person(&["memory", "run"]);
    assert!(out.contains("1 updated") && out.contains("0 kept"), "{out}");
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
    confirmed(&h, TODAY, "a.md");
    let review = "review: 2026-12-29\n";
    assert!(read(&h, "a.md").contains(review));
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
    assert!(read(&h, "a.md").contains(review), "{}", read(&h, "a.md"));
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
    h.person(&["memory", "run"]);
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
            "---\nowner: \"riley\"\n---\negret\n",
        ),
        ("3-permanent/single.md", "---\nowner: 'riley'\n---\negret\n"),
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
        assert!(read(&h, rel).contains("owner: riley\n"), "{rel}");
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

/// A home whose record of the notes was lost with nothing left that says what it fenced.
fn lost() -> Home {
    let h = home(&[(NOTE, TEXT)]);
    let cache = h.index_db();
    for name in [files::BRAIN, files::CACHE] {
        for end in ["", "-wal", "-shm"] {
            let _ = fs::remove_file(cache.with_file_name(format!("{name}{end}")));
        }
    }
    h.run(&["index"]);
    h
}

/// What the call recorder is told about someone who never said no.
fn may_record(h: &Home) -> String {
    let out = h
        .brain()
        .args(["people", "may-record"])
        .write_stdin(r#"{"scope":"record","who":[{"names":["Sam Example"]}]}"#)
        .output()
        .unwrap();
    String::from_utf8(out.stdout).unwrap().trim_end().to_owned()
}

const ASKED: &str = "calls confirm with fence_loss";

#[test]
fn status_says_a_fence_loss_until_it_is_answered() {
    let h = lost();
    for run in ["first", "second"] {
        let said = h.run(&["status"]);
        assert!(said.contains(ASKED), "{run}: {said}");
    }
}

#[test]
fn confirm_fence_loss_is_the_persons_yes_to_recording_again() {
    let h = lost();
    assert_eq!(may_record(&h), r#"{"verdict":"deny","pids":[]}"#);

    let said = confirmed(&h, TODAY, "fence_loss");

    assert!(said.contains("brain may record people again"), "{said}");
    assert_eq!(may_record(&h), r#"{"verdict":"allow"}"#);
    let status = h.run(&["status"]);
    assert!(!status.contains(ASKED), "{status}");
    let (said, failed) = confirm(&h, TODAY, "fence_loss");
    assert!(failed, "{said}");
    assert!(said.contains("no fence_loss notice is waiting"), "{said}");
}

#[test]
fn the_command_takes_the_persons_yes_to_a_fence_loss() {
    let h = lost();
    let said = h.run(&["confirm", "fence_loss"]);
    assert!(said.contains("brain may record people again"), "{said}");
    assert_eq!(may_record(&h), r#"{"verdict":"allow"}"#);
}
