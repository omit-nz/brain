//! A room post given a time: held in brain's data folder, never the vault, and posted by the
//! daemon once it is due. Every name here is made up.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use serde_json::Value;

use super::Home;

/// The time every command but the daemon's runs at.
const T: &str = "2026-11-26T08:00:00Z";
/// An hour after `T`.
const T1: &str = "2026-11-26T09:00:00Z";
const UTC: &str = "UTC";
const AUCKLAND: &str = "Pacific/Auckland";

/// brain set up over a vault folder inside one of its own, so the vault can be moved away and
/// back, and indexed once so it has its mark.
fn home() -> Home {
    let h = Home::new();
    h.init_at(&vault(&h));
    h.set_up();
    h.run(&["index"]);
    h
}

fn vault(h: &Home) -> PathBuf {
    h.vault.path().join("v")
}

fn data(h: &Home) -> PathBuf {
    h.home.path().join("data")
}

/// `brain --now <now> <args>` in time zone `tz`, run from outside the vault so the vault can go.
fn brain_in(h: &Home, tz: &str, now: &str, args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut all = vec!["--now", now];
    all.extend_from_slice(args);
    let mut c = h.command();
    c.current_dir(h.vault.path())
        .env("TZ", tz)
        .envs(env.iter().copied())
        .args(&all);
    c.output().unwrap()
}

/// What a command that must succeed printed.
fn ok_in(h: &Home, tz: &str, now: &str, args: &[&str]) -> String {
    let out = brain_in(h, tz, now, args, &[]);
    assert!(
        out.status.success(),
        "brain {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn ok(h: &Home, args: &[&str]) -> String {
    ok_in(h, UTC, T, args)
}

/// What a command that must exit 1 said on stderr.
fn refused_with(h: &Home, tz: &str, args: &[&str], env: &[(&str, &str)]) -> String {
    let out = brain_in(h, tz, T, args, env);
    assert_eq!(out.status.code(), Some(1), "brain {args:?} should fail");
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// The held files, by name, sorted.
fn held(h: &Home) -> Vec<String> {
    let Ok(entries) = fs::read_dir(data(h).join("room-scheduled")) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn held_json(h: &Home, name: &str) -> Value {
    let text = fs::read_to_string(data(h).join("room-scheduled").join(name)).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// Every file under `dir`, as paths relative to it.
fn files(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(entries) = fs::read_dir(dir) {
        for e in entries {
            let p = e.unwrap().path();
            if p.is_dir() {
                let name = p.file_name().unwrap().to_string_lossy().into_owned();
                out.extend(files(&p).into_iter().map(|f| format!("{name}/{f}")));
            } else {
                out.push(p.file_name().unwrap().to_string_lossy().into_owned());
            }
        }
    }
    out.sort();
    out
}

fn rooms(h: &Home) -> Vec<String> {
    files(&vault(h).join("rooms"))
}

/// The vault moved out of its place and back, for whatever runs in between.
fn with_vault_away<T>(h: &Home, f: impl FnOnce() -> T) -> T {
    let away = h.vault.path().join("away");
    fs::rename(vault(h), &away).unwrap();
    let out = f();
    fs::rename(&away, vault(h)).unwrap();
    out
}

#[test]
fn a_held_post_is_listed_and_is_in_no_room_and_no_search() {
    let h = home();
    let out = ok(
        &h,
        &[
            "room",
            "post",
            "For ana: pelicans",
            "--as",
            "ana",
            "--at",
            T1,
        ],
    );
    assert!(out.starts_with("held "), "{out}");
    assert_eq!(rooms(&h), Vec::<String>::new());
    let listed = ok(&h, &["room", "scheduled"]);
    for word in [
        "squads",
        "ana",
        "For ana: pelicans",
        "2026-11-26 09:00 +00:00",
    ] {
        assert!(listed.contains(word), "{word}: {listed}");
    }
    ok(&h, &["room", "post", "the pelicans are fed", "--as", "bo"]);
    h.run(&["index"]);
    let found = h.json(&["search", "--json", "--rooms", "pelicans"]);
    let paths: Vec<&str> = found["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths.len(), 1, "{found}");
    assert!(paths[0].starts_with("rooms/squads/"), "{found}");
    assert!(!found.to_string().contains("For ana"), "{found}");
}

#[test]
fn a_local_time_is_held_as_its_instant() {
    let h = home();
    let out = ok_in(
        &h,
        AUCKLAND,
        T,
        &["room", "post", "pelicans", "--at", "2026-11-27 09:00"],
    );
    assert!(out.contains("2026-11-27 09:00 +13:00"), "{out}");
    let names = held(&h);
    assert_eq!(names.len(), 1);
    assert_eq!(held_json(&h, &names[0])["at"], "2026-11-26T20:00:00Z");
    let listed: Value = serde_json::from_str(&ok_in(
        &h,
        AUCKLAND,
        T,
        &["room", "scheduled", "--room", "squads", "--json"],
    ))
    .unwrap();
    assert_eq!(listed.as_array().unwrap().len(), 1, "{listed}");
    assert_eq!(listed[0]["at"], "2026-11-26T20:00:00Z", "{listed}");
    let other: Value =
        serde_json::from_str(&ok(&h, &["room", "scheduled", "--room", "ops", "--json"])).unwrap();
    assert_eq!(other, serde_json::json!([]));
    let away = with_vault_away(&h, || ok(&h, &["room", "scheduled"]));
    assert!(away.contains("the vault is missing"), "{away}");
}

#[test]
fn a_vault_with_no_mark_refuses() {
    let h = home();
    fs::remove_file(vault(&h).join(".brain")).unwrap();
    refused_with(&h, UTC, &["room", "post", "pelicans", "--at", T1], &[]);
    assert_eq!(held(&h), Vec::<String>::new());
}

#[test]
fn scheduling_with_no_daemon_says_so_and_still_holds() {
    let h = home();
    let out = ok(&h, &["room", "post", "pelicans", "--at", T1]);
    assert!(out.contains("brain daemon"), "{out}");
    assert_eq!(held(&h).len(), 1);
}

#[test]
fn a_time_that_cannot_be_kept_is_refused_and_nothing_is_held() {
    let h = home();
    let long = "a".repeat(49);
    let cases: [(&str, &[&str]); 9] = [
        (UTC, &["pelicans", "--at", "2026-11-26T07:00:00Z"]),
        (UTC, &["pelicans", "--at", T]),
        (UTC, &["pelicans", "--at", "tomorrow"]),
        // Auckland's clocks go forward over this, and back over the next.
        (AUCKLAND, &["pelicans", "--at", "2027-09-26 02:30"]),
        (AUCKLAND, &["pelicans", "--at", "2027-04-04 02:30"]),
        (AUCKLAND, &["pelicans", "--at", "2027-01-01"]),
        (UTC, &["   ", "--at", T1]),
        (UTC, &["pelicans", "--room", "Bad Room", "--at", T1]),
        (UTC, &["pelicans", "--as", &long, "--at", T1]),
    ];
    for (tz, args) in cases {
        let mut all = vec!["room", "post"];
        all.extend_from_slice(args);
        let said = refused_with(&h, tz, &all, &[]);
        if tz == AUCKLAND {
            assert!(said.contains("offset"), "{args:?}: {said}");
        }
        assert_eq!(held(&h), Vec::<String>::new(), "{args:?}");
    }
    assert_eq!(rooms(&h), Vec::<String>::new());
}

#[test]
fn a_session_cannot_schedule_as_the_owner() {
    let h = home();
    let said = refused_with(
        &h,
        UTC,
        &["room", "post", "pelicans", "--at", T1],
        &[("CLAUDE_CODE_SESSION_ID", "aaaaaaaa-1")],
    );
    assert!(said.contains("cannot post as"), "{said}");
    assert_eq!(held(&h), Vec::<String>::new());
}
