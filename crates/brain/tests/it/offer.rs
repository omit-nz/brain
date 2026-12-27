//! The state setup's offer is kept in: `setup.json`, and `brain setup reminders`.

use std::fs;
use std::path::PathBuf;

use serde_json::{Value, json};

use super::Home;

fn state_path(h: &Home) -> PathBuf {
    h.home.path().join("data/setup.json")
}

fn state(h: &Home) -> Value {
    serde_json::from_str(&fs::read_to_string(state_path(h)).unwrap()).unwrap()
}

fn written(h: &Home, name: &str, text: &str) {
    let data = h.home.path().join("data");
    brain_platform::fs::create_dir_private(&data).unwrap();
    fs::write(data.join(name), text).unwrap();
}

/// The names of the unreadable files set aside, sorted.
fn set_aside(h: &Home) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(h.home.path().join("data"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .filter(|n| n.starts_with("setup-unreadable-"))
        .collect();
    names.sort();
    names
}

#[test]
fn reminders_off_and_on_need_no_config_and_keep_the_rest() {
    let h = Home::new();
    written(&h, "setup.json", r#"{"offered_at":"2026-11-01T00:00:00Z"}"#);
    h.run(&["setup", "reminders", "off"]);
    assert_eq!(state(&h)["reminders_off"], json!(true));
    assert_eq!(state(&h)["offered_at"], json!("2026-11-01T00:00:00Z"));
    assert!(!h.home.path().join("config/config.toml").exists());
    h.run(&["setup", "reminders", "on"]);
    assert_eq!(state(&h)["reminders_off"], json!(false));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(state_path(&h)).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[test]
fn reminders_waits_for_the_setup_lock() {
    let h = Home::new();
    written(&h, "setup.json", "{}");
    let held = brain_platform::fs::Lock::acquire(&h.home.path().join("data/setup.lock")).unwrap();
    let mut child = h
        .command()
        .args(["setup", "reminders", "off"])
        .stdout(std::process::Stdio::null())
        .env("BRAIN_TEST_SAY_WAITS", "1")
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    crate::until_said(&mut child, "waiting for the lock setup.lock");
    drop(held);
    assert!(child.wait().unwrap().success());
}

#[test]
fn reminders_over_a_corrupt_file_changes_nothing_else() {
    let h = Home::new();
    written(&h, "setup.json", "{not json");
    let out = h
        .brain()
        .args(["--now", "2026-11-29T00:00:00Z", "setup", "reminders", "off"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("run the command again"), "{err}");
    assert!(!state_path(&h).exists());
    let aside = set_aside(&h);
    assert_eq!(aside.len(), 1, "{aside:?}");
    assert!(
        aside[0].starts_with("setup-unreadable-2026-11-"),
        "{aside:?}"
    );
    assert_eq!(
        fs::read_to_string(h.home.path().join("data").join(&aside[0])).unwrap(),
        "{not json"
    );
}

#[test]
fn status_names_a_set_aside_prompt_state() {
    let name = "setup-unreadable-2026-11-29.json";
    let h = Home::new();
    written(&h, name, "{not json");
    let out = h.brain().arg("status").output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains(name), "{err}");
    h.init();
    let says = |h: &Home| {
        let text = h.run(&["status"]);
        let line = text.lines().find(|l| l.contains(name));
        let line = line.unwrap_or_else(|| panic!("{text}"));
        assert!(line.contains("reminders started again"), "{line}");
        assert!(line.contains("brain setup reminders off"), "{line}");
        assert_eq!(
            h.json(&["status", "--json"])["setup_unreadable"],
            json!([name])
        );
    };
    says(&h);
    // An index built over one vault, asked about from another.
    h.run(&["index"]);
    let other = tempfile::tempdir().unwrap();
    h.run(&[
        "init",
        "--me",
        "riley",
        "--vault",
        other.path().to_str().unwrap(),
    ]);
    says(&h);
}

fn hook_command(h: &Home, point: &str) -> std::process::Command {
    let mut c = h.command();
    c.args(["hook", point])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    c
}

fn send(c: &mut std::process::Command, payload: &str) -> std::process::Child {
    use std::io::Write;
    let mut child = c.spawn().unwrap();
    let _ = child.stdin.take().unwrap().write_all(payload.as_bytes());
    child
}

/// A hook's stdout and stderr; it never exits non-zero.
fn hooked(h: &Home, point: &str, payload: &str) -> (String, String) {
    let out = send(&mut hook_command(h, point), payload)
        .wait_with_output()
        .unwrap();
    assert!(out.status.success());
    (
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

const PAYLOAD: &str = r#"{"session_id":"s-1"}"#;

fn started(h: &Home) -> String {
    hooked(h, "session-start", PAYLOAD).0
}

const OFFERS: &str = "brain's setup has not run on this computer";

/// Every entry under the brain home, as paths under it.
fn entries(h: &Home) -> Vec<String> {
    let mut out = Vec::new();
    let mut folders = vec![h.home.path().to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let under = path.strip_prefix(h.home.path()).unwrap();
            out.push(under.to_string_lossy().replace('\\', "/"));
            if path.is_dir() {
                folders.push(path);
            }
        }
    }
    out.sort();
    out
}

#[test]
fn a_hook_before_setup_writes_only_its_prompt_state() {
    let h = Home::new();
    let said: Value = serde_json::from_str(&started(&h)).unwrap();
    let out = &said["hookSpecificOutput"];
    assert_eq!(out["hookEventName"], "SessionStart");
    let context = out["additionalContext"].as_str().unwrap();
    assert!(context.starts_with(OFFERS), "{context}");
    assert_eq!(entries(&h), ["data", "data/setup.json", "data/setup.lock"]);
    assert_eq!(fs::read_dir(h.user.path()).unwrap().count(), 0);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: PathBuf| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(h.home.path().join("data")), 0o700);
        assert_eq!(mode(state_path(&h)), 0o600);
    }
}

#[test]
fn every_other_hook_point_does_nothing_before_setup() {
    let h = Home::new();
    for point in ["prompt", "stop", "session-end"] {
        assert_eq!(hooked(&h, point, PAYLOAD).0, "", "{point}");
    }
    assert_eq!(entries(&h), Vec::<String>::new());
}

#[test]
fn the_offer_snoozes_for_seven_days() {
    let h = Home::new();
    assert!(started(&h).contains(OFFERS));
    let at = |key: &str| -> jiff::Timestamp { state(&h)[key].as_str().unwrap().parse().unwrap() };
    let offered = at("offered_at");
    let week = jiff::SignedDuration::from_hours(7 * 24);
    assert_eq!(at("snoozed_until").duration_since(offered), week);
    assert_eq!(started(&h), "");
    let mut later = state(&h);
    later["snoozed_until"] = json!("2000-01-01T00:00:00Z");
    written(&h, "setup.json", &later.to_string());
    assert!(started(&h).contains(OFFERS));
    assert_eq!(at("offered_at"), offered);
}

#[test]
fn reminders_off_silences_the_hook_and_on_brings_it_back() {
    let h = Home::new();
    h.run(&["setup", "reminders", "off"]);
    assert_eq!(started(&h), "");
    h.run(&["setup", "reminders", "on"]);
    assert!(started(&h).contains(OFFERS));
}

#[test]
fn two_hooks_at_once_say_the_offer_once() {
    for _ in 0..10 {
        let h = Home::new();
        let both = [0, 1].map(|_| send(&mut hook_command(&h, "session-start"), PAYLOAD));
        let said = both
            .map(|child| child.wait_with_output().unwrap().stdout)
            .into_iter()
            .filter(|out| !out.is_empty())
            .count();
        assert_eq!(said, 1);
    }
}

#[test]
fn a_held_setup_lock_makes_the_hook_say_nothing() {
    let h = Home::new();
    let data = h.home.path().join("data");
    brain_platform::fs::create_dir_private(&data).unwrap();
    let held = brain_platform::fs::Lock::acquire(&data.join("setup.lock")).unwrap();
    assert_eq!(
        hooked(&h, "session-start", PAYLOAD),
        (String::new(), String::new())
    );
    assert!(!state_path(&h).exists());
    drop(held);
}

/// `setup.json` as a link to a file holding `text`, which stays outside the data folder.
#[cfg(unix)]
fn linked(h: &Home, text: &str) -> PathBuf {
    let target = h.vault.path().join("target.json");
    fs::write(&target, text).unwrap();
    written(h, "other", "");
    std::os::unix::fs::symlink(&target, state_path(h)).unwrap();
    target
}

#[cfg(unix)]
#[test]
fn a_setup_json_that_cannot_be_moved_offers_nothing() {
    let h = Home::new();
    let target = linked(&h, "{not json");
    for _ in 0..2 {
        assert_eq!(started(&h), "");
    }
    assert!(fs::symlink_metadata(state_path(&h)).unwrap().is_symlink());
    assert_eq!(fs::read_to_string(target).unwrap(), "{not json");
}

#[cfg(unix)]
#[test]
fn an_offer_that_cannot_be_recorded_is_not_said() {
    let h = Home::new();
    linked(&h, "{}");
    assert_eq!(started(&h), "");
}

#[test]
fn a_corrupt_setup_json_says_nothing_and_crashes_nothing() {
    let before = Home::new();
    written(&before, "setup.json", "{not json");
    assert_eq!(started(&before), "");
    let configured = Home::new();
    configured.init_without_setup();
    written(&configured, "setup.json", "{not json");
    assert!(!started(&configured).contains(OFFERS));
}

#[test]
fn a_corrupt_setup_json_is_moved_aside_once() {
    let h = Home::new();
    written(&h, "setup.json", "{not json");
    assert_eq!(started(&h), "");
    assert_eq!(set_aside(&h).len(), 1);
    assert!(!state_path(&h).exists());
    assert!(started(&h).contains(OFFERS));
    assert_eq!(set_aside(&h).len(), 1);
    written(&h, "setup.json", "{not json");
    assert_eq!(started(&h), "");
    let names = set_aside(&h);
    assert!(
        names.len() == 2 && names.iter().any(|n| n.ends_with("-1.json")),
        "{names:?}"
    );
}

/// `brain connect` checks the hook command with an empty payload.
#[test]
fn the_connect_probe_takes_no_offer() {
    let h = Home::new();
    assert_eq!(hooked(&h, "session-start", "").0, "");
    assert_eq!(entries(&h), Vec::<String>::new());
}

#[test]
fn an_install_that_never_ran_setup_is_offered_it_beside_the_brief() {
    let h = Home::new();
    h.init_without_setup();
    h.usage("send = false");
    h.put("due.md", "---\nowner: riley\nreview: 2020-01-01\n---\nx\n");
    h.run(&["index"]);
    let said = started(&h);
    assert!(said.contains("<brain-notes>"), "{said}");
    assert!(said.contains(OFFERS), "{said}");
    let traces = brain_reflex::trace::Store::open(&h.home.path().join("data/traces.db")).unwrap();
    let held = traces.runs().unwrap().iter().any(|run| {
        let spans = traces.spans(&run.id).unwrap();
        spans.iter().any(|span| span.name == "setup-offer")
    });
    assert!(held, "no setup-offer step was recorded");
}

#[test]
fn a_set_up_install_is_offered_nothing() {
    let h = Home::new();
    h.init();
    assert!(!started(&h).contains(OFFERS));
    assert!(!state_path(&h).exists());
}
