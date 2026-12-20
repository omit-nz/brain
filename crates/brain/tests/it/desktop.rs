//! Each caller of the window on Windows and on a Linux desktop, with a program standing in for
//! PowerShell or `zenity`, and with no desktop at all.

use std::fs;
use std::time::Duration;

use serde_json::json;

use crate::Home;
use crate::daemon::{Daemon, until};
use crate::hours::{counted, lock};
use crate::hours_bridge::Bridge;
use crate::mcp::Mcp;
use crate::memory_trim::Claude;

/// The environment of a desktop whose window notes each time it opens and answers `yes` or no.
fn desktop(h: &Home, yes: bool) -> Vec<(&'static str, String)> {
    let shown = h.home.path().join("shown").display().to_string();
    let name = format!("window-{yes}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let answer = if yes {
            "for a; do case $a in --extra-button=*) echo \"${a#*=}\";; esac; done\nexit $ZENITY_EXTRA"
        } else {
            "exit 0"
        };
        let path = h.home.path().join(name);
        let script = format!("#!/bin/sh\ncat >/dev/null\necho >> '{shown}'\n{answer}\n");
        fs::write(&path, script).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        vec![
            ("BRAIN_ZENITY", path.display().to_string()),
            ("DISPLAY", ":99".to_string()),
        ]
    }
    #[cfg(windows)]
    {
        let code = if yes { 0 } else { 10 };
        let path = h.home.path().join(format!("{name}.cmd"));
        let script = format!("@echo x>> \"{shown}\"\r\n@exit /b {code}\r\n");
        fs::write(&path, script).unwrap();
        vec![("BRAIN_POWERSHELL", path.display().to_string())]
    }
}

fn opened(h: &Home) -> usize {
    fs::read_to_string(h.home.path().join("shown")).map_or(0, |s| s.lines().count())
}

fn borrowed<'a>(env: &'a [(&'static str, String)]) -> Vec<(&'a str, &'a str)> {
    env.iter().map(|(k, v)| (*k, v.as_str())).collect()
}

/// A daemon that looks often, on the desktop of `env`.
fn daemon(h: &Home, env: &[(&'static str, String)]) -> Daemon {
    let mut env = borrowed(env);
    env.push(("BRAIN_TEST_REQUEST_EVERY_MS", "50"));
    env.push(("BRAIN_TEST_FOLLOW_EVERY_MS", "100"));
    Daemon::start_with(h, &env)
}

/// Several looks of a daemon, for what must not happen in them.
fn a_while() {
    std::thread::sleep(Duration::from_secs(2));
}

fn brain(h: &Home, env: &[(&'static str, String)], args: &[&str]) -> (bool, String) {
    let out = h.brain().envs(borrowed(env)).args(args).output().unwrap();
    let said = [out.stdout, out.stderr].concat();
    (
        out.status.success(),
        String::from_utf8_lossy(&said).into_owned(),
    )
}

#[test]
fn share_asks_on_a_desktop() {
    let h = Home::new();
    h.init();
    h.put("work/a.md", "quokka\n");
    h.run(&["index"]);
    let env = desktop(&h, true);
    let d = daemon(&h, &env);
    until(
        "the request taken",
        || brain(&h, &env, &["share", "work"]).0,
        || d.stderr(),
    );
    until("the window", || opened(&h) >= 1, || d.stderr());
}

#[test]
fn hours_on_asks_on_a_desktop() {
    let h = Home::new();
    h.init();
    let (ok, said) = brain(&h, &desktop(&h, true), &["hours", "on"]);
    assert!(ok && said.contains("hours: on"), "{said}");
    assert_eq!(opened(&h), 1);
}

#[test]
fn hours_on_with_no_window_refuses() {
    let h = Home::new();
    h.init();
    let (ok, said) = brain(&h, &[], &["hours", "on"]);
    assert!(!ok && said.contains("cannot open one"), "{said}");
}

fn reopen(b: &Bridge, env: &[(&'static str, String)]) -> (String, bool) {
    let mut env = borrowed(env);
    env.push(("TZ", "UTC"));
    let mut m = Mcp::start_with(&b.h, &env);
    m.text("hours", json!({"action": "reopen", "week": "2026-11-02"}))
}

fn reviewed(b: &Bridge) -> bool {
    b.hours()
        .query_row(
            "SELECT count(*) FROM weeks WHERE locked_at_ms IS NOT NULL",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
        > 0
}

#[test]
fn reopening_a_week_waits_for_the_window_on_a_desktop() {
    let b = counted();
    lock(&b);
    let (said, err) = reopen(&b, &desktop(&b.h, true));
    assert!(!err && said.contains("a window asks the person"), "{said}");
}

#[test]
fn reopening_a_reviewed_week_with_no_window_is_refused() {
    let b = counted();
    lock(&b);
    let (said, err) = reopen(&b, &[]);
    assert!(err && said.contains("cannot open one"), "{said}");
}

#[test]
fn the_daemon_asks_about_hours_on_a_desktop() {
    let b = counted();
    lock(&b);
    let env = desktop(&b.h, true);
    reopen(&b, &env);
    let d = daemon(&b.h, &env);
    until("the week opened", || !reviewed(&b), || d.stderr());
    assert!(opened(&b.h) >= 1);
}

#[test]
fn the_daemon_asks_nothing_about_hours_with_no_window() {
    let b = counted();
    lock(&b);
    reopen(&b, &desktop(&b.h, true));
    let _d = daemon(&b.h, &[]);
    a_while();
    assert_eq!(opened(&b.h), 0);
    assert!(reviewed(&b));
}

#[test]
fn memory_trim_asks_on_a_desktop() {
    let claude = Claude::new(200);
    let h = claude.followed();
    let d = daemon(&h, &desktop(&h, true));
    until("the window", || opened(&h) == 1, || d.stderr());
}

#[test]
fn memory_trim_asks_nothing_with_no_window() {
    let claude = Claude::new(200);
    let h = claude.followed();
    let _d = daemon(&h, &[]);
    a_while();
    assert!(!h.home.path().join("data/memory-trim.json").exists());
}
