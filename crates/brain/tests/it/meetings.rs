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

const QUESTION: &str = "Is anyone on this call an omit client? [y/N] ";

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
    ran(&meet(&h, &[], "\n"));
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
fn check_retry_and_drop_ask_nothing_and_are_held() {
    for action in ["check", "retry", "drop"] {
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
        ("\n", false),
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
    ran(&meet(&h, &[], "\n"));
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
