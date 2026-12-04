//! Who may read a meeting: the folder `brain meet` is given to write its note into.

use std::fs;
use std::path::PathBuf;
use std::process::Output;

use serde_json::json;

use super::Home;
use super::extension::install;
use super::mcp::Mcp;

/// A stand-in for brain-meet: it writes one note into the folder brain gave it, and says where and
/// with what it was run. The note is due, owned and private, so every surface that could show a
/// note would show this one.
const MEET: &str = r#"#!/bin/sh
printf '%s' "$BRAIN_NOTES" > "$BRAIN_HOME/last-notes"
printf '%s' "$*" > "$BRAIN_HOME/last-args"
printf '%s' "$BRAIN_HELD" > "$BRAIN_HOME/last-held"
printf '%s' "$BRAIN_AI" > "$BRAIN_HOME/last-ai"
printf '%s' "$BRAIN_BIN" > "$BRAIN_HOME/last-bin"
cat > "$BRAIN_NOTES/2026-12-02-1400-meeting.md" <<'END'
---
kind: history
visibility: private
owner: robin
review: 2026-01-01
minutes: 3
with: ["Zebedee Quill"]
---

# Meeting, 2 December 2026 14:00

**Zebedee Quill** (0:00): the quokkaphrase is agreed.
END
"#;

const QUESTION: &str = "Is anyone on this call an omit client? [y/n] ";

fn set_up() -> Home {
    let h = Home::new();
    h.init();
    install(&h, "meet", MEET);
    h
}

fn config(h: &Home) -> PathBuf {
    h.home.path().join("config/config.toml")
}

fn ai(h: &Home, on: bool) {
    let text = fs::read_to_string(config(h)).unwrap();
    let kept = text.split("[meetings]").next().unwrap().trim_end();
    fs::write(config(h), format!("{kept}\n\n[meetings]\nai = {on}\n")).unwrap();
}

/// `brain meet` as typed in a terminal, with `typed` as what the person types.
fn meet(h: &Home, args: &[&str], typed: &str) -> Output {
    h.brain()
        .arg("meet")
        .args(args)
        .env("BRAIN_TEST_TERMINAL", "1")
        .write_stdin(typed.to_string())
        .output()
        .unwrap()
}

fn ran(out: &Output) {
    assert!(out.status.success(), "{out:?}");
}

fn last_notes(h: &Home) -> Option<PathBuf> {
    fs::read_to_string(h.home.path().join("last-notes"))
        .ok()
        .map(PathBuf::from)
}

fn held(h: &Home) -> PathBuf {
    h.home.path().join("data/plugins/meet/notes")
}

fn readable(h: &Home) -> PathBuf {
    h.vault.path().canonicalize().unwrap().join("meetings")
}

fn said(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// What each surface that speaks to a model says after the index has caught up: the person's own
/// search over MCP, company search, the due list, the session-start hook and `brain search`.
struct Surfaces {
    mine: String,
    company: String,
    due: String,
    hook: String,
    cli: String,
}

fn surfaces(h: &Home) -> Surfaces {
    h.run(&["index"]);
    h.share_all();
    let mut m = Mcp::start(h);
    let query = json!({"query": "quokkaphrase"});
    let mine = m.text("search_my_brain", query.clone()).0;
    let company = m.text("search_company", query).0;
    let due = m.text("due", json!({})).0;
    let payload = json!({
        "session_id": "s1",
        "cwd": h.user.path(),
        "hook_event_name": "SessionStart",
        "source": "startup"
    });
    let hook = h
        .brain()
        .args(["hook", "session-start"])
        .write_stdin(payload.to_string())
        .output()
        .unwrap();
    let cli = h.run(&["search", "quokkaphrase"]);
    Surfaces {
        mine,
        company,
        due,
        hook: said(&hook),
        cli,
    }
}

#[test]
fn a_held_meeting_reaches_no_model_facing_surface() {
    // Held because the setting is off, and held because a client is on the call.
    for (on, typed) in [(false, ""), (true, "y\n")] {
        let h = set_up();
        ai(&h, on);
        ran(&meet(&h, &[], typed));
        assert_eq!(last_notes(&h).unwrap(), held(&h));
        let s = surfaces(&h);
        for (name, text) in [
            ("search_my_brain", s.mine),
            ("search_company", s.company),
            ("due", s.due),
            ("session start", s.hook),
            ("brain search", s.cli),
        ] {
            for secret in ["quokkaphrase is agreed", "Zebedee", "meeting.md"] {
                assert!(!text.contains(secret), "ai {on}, {name}: {text}");
            }
        }
    }
}

/// The control for the test above: with the setting on and no client, the same surfaces show it.
#[test]
fn an_ai_readable_meeting_is_found_by_the_persons_own_search_only() {
    let h = set_up();
    ai(&h, true);
    ran(&meet(&h, &[], "n\n"));
    assert_eq!(last_notes(&h).unwrap(), readable(&h));
    let s = surfaces(&h);
    assert!(s.mine.contains("quokkaphrase is agreed"), "{}", s.mine);
    assert!(s.cli.contains("meeting.md"), "{}", s.cli);
    assert!(s.due.contains("meeting.md"), "{}", s.due);
    assert!(s.hook.contains("meeting.md"), "{}", s.hook);
    for secret in ["quokkaphrase is agreed", "Zebedee", "meeting.md"] {
        assert!(!s.company.contains(secret), "{}", s.company);
    }
}

#[test]
fn no_ai_holds_the_call_and_asks_nothing() {
    let h = set_up();
    ai(&h, true);
    let out = meet(&h, &["--no-ai"], "");
    ran(&out);
    assert!(!said(&out).contains(QUESTION), "{out:?}");
    assert_eq!(last_notes(&h).unwrap(), held(&h));
    assert_eq!(
        fs::read_to_string(h.home.path().join("last-args")).unwrap(),
        ""
    );
}

#[test]
fn check_permissions_retry_and_drop_ask_nothing_and_are_held() {
    for action in ["check", "permissions", "retry", "drop"] {
        let h = set_up();
        ai(&h, true);
        let out = meet(&h, &[action], "");
        ran(&out);
        assert!(!said(&out).contains(QUESTION), "{action}: {out:?}");
        assert_eq!(last_notes(&h).unwrap(), held(&h), "{action}");
    }
}

#[test]
fn with_the_setting_off_nothing_is_asked() {
    let h = set_up();
    let out = meet(&h, &[], "");
    ran(&out);
    assert!(!said(&out).contains(QUESTION), "{out:?}");
}

#[test]
fn a_yes_or_a_no_is_taken_in_either_case_and_length() {
    for (typed, client) in [
        ("y\n", true),
        ("YES\n", true),
        ("n\n", false),
        ("No\n", false),
    ] {
        let h = set_up();
        ai(&h, true);
        let out = meet(&h, &[], typed);
        ran(&out);
        assert!(said(&out).contains(QUESTION), "{out:?}");
        let want = if client { held(&h) } else { readable(&h) };
        assert_eq!(last_notes(&h).unwrap(), want, "{typed:?}");
    }
}

#[test]
fn an_unclear_answer_is_asked_again() {
    let h = set_up();
    ai(&h, true);
    let out = meet(&h, &[], "maybe\ny\n");
    ran(&out);
    assert_eq!(said(&out).matches(QUESTION).count(), 2, "{out:?}");
    assert_eq!(last_notes(&h).unwrap(), held(&h));
}

/// Neither answer is taken for the person: Enter alone is asked again.
#[test]
fn enter_alone_is_asked_again() {
    let h = set_up();
    ai(&h, true);
    let out = meet(&h, &[], "\ny\n");
    ran(&out);
    assert_eq!(said(&out).matches(QUESTION).count(), 2, "{out:?}");
    assert_eq!(last_notes(&h).unwrap(), held(&h));
}

#[test]
fn end_of_input_at_the_question_runs_nothing() {
    let h = set_up();
    ai(&h, true);
    let out = meet(&h, &[], "");
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(last_notes(&h), None);
}

#[test]
fn without_a_terminal_the_question_runs_nothing() {
    let h = set_up();
    ai(&h, true);
    let out = h
        .brain()
        .arg("meet")
        .write_stdin("n\n".to_string())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(said(&out).contains("run it in a terminal"), "{out:?}");
    assert_eq!(last_notes(&h), None);
}

#[test]
fn changing_the_setting_moves_nothing() {
    let h = set_up();
    ran(&meet(&h, &[], ""));
    let kept = held(&h).join("2026-12-02-1400-meeting.md");
    assert!(kept.is_file());
    ai(&h, true);
    ran(&meet(&h, &[], "n\n"));
    let shared = readable(&h).join("2026-12-02-1400-meeting.md");
    assert!(kept.is_file() && shared.is_file());
    ai(&h, false);
    ran(&meet(&h, &[], ""));
    assert!(kept.is_file() && shared.is_file());
}

#[test]
fn the_setting_survives_a_config_save() {
    let h = set_up();
    ai(&h, true);
    h.run(&["usage", "off"]);
    let text = fs::read_to_string(config(&h)).unwrap();
    assert!(text.contains("[meetings]\nai = true"), "{text}");
}

/// A note as brain-meet leaves it, in `folder`.
fn note(folder: &std::path::Path, name: &str, minutes: u32) -> PathBuf {
    fs::create_dir_all(folder).unwrap();
    let path = folder.join(name);
    let text = format!(
        "---\nkind: history\nvisibility: private\nminutes: {minutes}\nwith: [\"Zebedee Quill\"]\n---\n\n\
         **Zebedee Quill** (0:00): the quokkaphrase is agreed.\n"
    );
    fs::write(&path, text).unwrap();
    path
}

/// One held meeting and one readable, older and newer.
fn two() -> (Home, PathBuf, PathBuf) {
    let h = set_up();
    let older = note(&held(&h), "2026-12-02-1400-meeting.md", 3);
    let newer = note(&readable(&h), "2026-12-03-0930-meeting.md", 12);
    (h, older, newer)
}

/// `BRAIN_OPEN` as a script that keeps the arguments it was run with, one to a line.
fn opener(h: &Home) -> (PathBuf, PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let script = h.user.path().join("opener");
    let got = h.user.path().join("opened");
    fs::write(
        &script,
        format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\n", got.display()),
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    (script, got)
}

fn open(h: &Home, args: &[&str]) -> (Output, Vec<String>) {
    let (script, got) = opener(h);
    let out = h
        .brain()
        .args(["meetings", "open"])
        .args(args)
        .env("BRAIN_OPEN", script)
        .output()
        .unwrap();
    let argv = fs::read_to_string(got)
        .map(|s| s.lines().map(str::to_string).collect())
        .unwrap_or_default();
    (out, argv)
}

#[test]
fn meetings_lists_both_places_newest_first() {
    let (h, ..) = two();
    // A second call in the same minute is the newer of the two.
    note(&held(&h), "2026-12-02-1400-meeting-2.md", 4);
    note(&held(&h), "not-a-meeting.md", 9);
    assert_eq!(
        h.run(&["meetings"]),
        "1  2026-12-03 09:30  12 min\n2  2026-12-02 14:00  4 min\n3  2026-12-02 14:00  3 min\n"
    );
}

#[test]
fn with_none_meetings_says_so() {
    assert_eq!(set_up().run(&["meetings"]), "no meetings yet\n");
}

#[test]
fn meetings_print_no_name_and_no_text() {
    let (h, ..) = two();
    let listed = h.run(&["meetings"]);
    let (out, _) = open(&h, &["2"]);
    ran(&out);
    for text in [listed, said(&out)] {
        for secret in ["Zebedee", "quokkaphrase", "meeting.md"] {
            assert!(!text.contains(secret), "{text}");
        }
    }
}

#[test]
fn open_hands_the_nth_newest_to_textedit() {
    let (h, older, _) = two();
    let (out, argv) = open(&h, &["2"]);
    ran(&out);
    assert_eq!(argv, ["-a", "TextEdit", older.to_str().unwrap()]);
}

#[test]
fn open_with_no_number_takes_the_newest() {
    let (h, _, newer) = two();
    let (out, argv) = open(&h, &[]);
    ran(&out);
    assert_eq!(argv, ["-a", "TextEdit", newer.to_str().unwrap()]);
}

#[test]
fn open_with_no_such_meeting_says_so() {
    let (h, ..) = two();
    let (out, argv) = open(&h, &["3"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(said(&out).contains("there is no meeting 3"), "{out:?}");
    assert!(argv.is_empty());
}

#[test]
fn a_link_in_a_meetings_folder_is_not_a_meeting() {
    let h = set_up();
    let elsewhere = h.user.path().join("elsewhere.md");
    fs::write(&elsewhere, "---\nminutes: 5\n---\n").unwrap();
    fs::create_dir_all(held(&h)).unwrap();
    std::os::unix::fs::symlink(&elsewhere, held(&h).join("2026-12-04-1000-meeting.md")).unwrap();
    assert_eq!(h.run(&["meetings"]), "no meetings yet\n");
}

#[test]
fn an_editor_that_fails_is_said() {
    let (h, ..) = two();
    let out = h
        .brain()
        .args(["meetings", "open"])
        .env("BRAIN_OPEN", "/usr/bin/false")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(said(&out).contains("opening the meeting"), "{out:?}");
}

fn kept(h: &Home, name: &str) -> String {
    fs::read_to_string(h.home.path().join(name)).unwrap_or_default()
}

#[test]
fn calls_asks_nothing_and_is_given_both_folders() {
    let h = set_up();
    ai(&h, true);
    let out = meet(&h, &["calls"], "");
    ran(&out);
    assert!(!said(&out).contains(QUESTION), "{out:?}");
    assert_eq!(last_notes(&h).unwrap(), readable(&h));
    assert_eq!(PathBuf::from(kept(&h, "last-held")), held(&h));
    assert_eq!(kept(&h, "last-ai"), "1");
    assert!(
        kept(&h, "last-bin").ends_with("brain"),
        "{}",
        kept(&h, "last-bin")
    );
}

#[test]
fn calls_is_told_when_the_setting_is_off() {
    let h = set_up();
    let out = meet(&h, &["calls"], "");
    ran(&out);
    assert_eq!(kept(&h, "last-ai"), "0");
}

#[test]
fn a_meeting_run_is_given_no_held_folder() {
    let h = set_up();
    ai(&h, false);
    ran(&meet(&h, &["--no-ai"], ""));
    assert_eq!(kept(&h, "last-held"), "");
}

#[test]
fn meetings_lists_a_call_note_with_its_source() {
    let (h, ..) = two();
    note(&readable(&h), "2026-12-03-1405-call-ab12cd34.md", 6);
    note(&readable(&h), "2026-12-03-1405-call-nothex12.md", 6);
    note(&held(&h), "2026-12-01-1100-call-00ff00ff.md", 2);
    assert_eq!(
        h.run(&["meetings"]),
        "1  2026-12-03 14:05  6 min  call\n2  2026-12-03 09:30  12 min\n3  2026-12-02 14:00  3 min\n4  2026-12-01 11:00  2 min  call\n"
    );
}

#[test]
fn a_held_call_is_not_in_the_index() {
    let h = set_up();
    note(&held(&h), "2026-12-03-1405-call-ab12cd34.md", 6);
    let s = surfaces(&h);
    for seen in [&s.mine, &s.company, &s.due, &s.cli] {
        assert!(!seen.contains("quokkaphrase"), "{seen}");
    }
}

#[test]
fn the_writing_folder_is_not_indexed() {
    let h = set_up();
    note(
        &readable(&h).join(".writing"),
        "2026-12-03-1405-call-ab12cd34.md.tmp.md",
        6,
    );
    let s = surfaces(&h);
    assert!(!s.mine.contains("quokkaphrase"), "{}", s.mine);
}

#[test]
fn a_call_and_a_meeting_in_one_minute_list_in_one_order() {
    let (h, ..) = two();
    note(&readable(&h), "2026-12-03-0930-call-ab12cd34.md", 5);
    note(&held(&h), "2026-12-03-0930-call-00ff00ff.md", 4);
    let first = h.run(&["meetings"]);
    assert_eq!(
        first,
        "1  2026-12-03 09:30  5 min  call\n2  2026-12-03 09:30  4 min  call\n3  2026-12-03 09:30  12 min\n4  2026-12-02 14:00  3 min\n"
    );
    assert_eq!(h.run(&["meetings"]), first);
}
