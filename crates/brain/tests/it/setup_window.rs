//! The setup tool's window: a person's yes on their own screen sets brain up; nothing else does.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::json;

use crate::Home;
use crate::daemon::Daemon;
use crate::mcp::{Mcp, snapshot};

const OPENED: &str = "A window on their screen asks whether to set up brain.";
const STILL_OPEN: &str = "is still open on their screen";
const NO: &str = "They did not set brain up, and nothing was written";

/// A stand-in for the windows: it notes each text shown, answers the setup window `setup` and the
/// counts window, or any other, `counts` (0 a yes, 1 a no), and with `hold` waits for `release`
/// to be there before it answers any window.
struct Windows {
    path: String,
    dir: tempfile::TempDir,
}

impl Windows {
    fn new(setup: u8, counts: u8, hold: bool) -> Windows {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().display();
        let wait = if hold {
            format!("until [ -e '{d}/release' ]; do sleep 0.1; done")
        } else {
            String::new()
        };
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n---\\n' \"$2\" >> '{d}/shown'\n\
             {wait}\nif [ \"$3\" = 'Set up brain' ]; then exit {setup}; fi\nexit {counts}\n"
        );
        let path = dir.path().join("window");
        fs::write(&path, script).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        let opened = dir.path().join("open");
        fs::write(&opened, format!("#!/bin/sh\necho \"$@\" >> '{d}/opened'\n")).unwrap();
        fs::set_permissions(&opened, fs::Permissions::from_mode(0o755)).unwrap();
        Windows {
            path: path.to_str().unwrap().to_string(),
            dir,
        }
    }

    fn shown(&self) -> Vec<String> {
        fs::read_to_string(self.dir.path().join("shown"))
            .unwrap_or_default()
            .split("\n---\n")
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect()
    }

    fn opened(&self) -> String {
        fs::read_to_string(self.dir.path().join("opened")).unwrap_or_default()
    }

    fn release(&self) {
        fs::write(self.dir.path().join("release"), "").unwrap();
    }

    fn server(&self, h: &Home, wait_ms: &str) -> Mcp {
        let git = h.user.path().join(".gitconfig");
        fs::write(&git, "[user]\nname = Test Person\n").unwrap();
        let open = self.dir.path().join("open");
        Mcp::start_with(
            h,
            &[
                ("BRAIN_TEST_DIALOG", &self.path),
                ("BRAIN_OPEN", open.to_str().unwrap()),
                ("GIT_CONFIG_GLOBAL", git.to_str().unwrap()),
                ("GIT_CONFIG_NOSYSTEM", "1"),
                ("BRAIN_TEST_SETUP_WAIT_MS", wait_ms),
            ],
        )
    }
}

/// Calls setup until it says what came of the window.
fn outcome(m: &mut Mcp) -> String {
    let started = Instant::now();
    loop {
        let (said, _) = m.text("setup", json!({}));
        if !said.starts_with(OPENED) && !said.contains(STILL_OPEN) {
            return said;
        }
        assert!(started.elapsed() < Duration::from_secs(120), "{said}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn config(h: &Home) -> Option<toml::Table> {
    let text = fs::read_to_string(h.home.path().join("config/config.toml")).ok()?;
    Some(text.parse().unwrap())
}

fn usage_on(h: &Home) -> bool {
    let config = config(h).unwrap();
    config
        .get("usage")
        .and_then(|u| u.get("send"))
        .is_none_or(|send| send.as_bool() == Some(true))
}

fn everything(h: &Home) -> Vec<(PathBuf, Option<Vec<u8>>)> {
    [h.home.path(), h.user.path()]
        .iter()
        .flat_map(|root| snapshot(root))
        .filter(|(path, _)| !path.ends_with(".gitconfig") && !path.ends_with("mcp.err"))
        .collect()
}

#[test]
fn a_no_writes_nothing() {
    let h = Home::new();
    let w = Windows::new(1, 0, false);
    let mut m = w.server(&h, "1000");
    let before = everything(&h);
    assert!(m.text("setup", json!({})).0.starts_with(OPENED));
    assert!(outcome(&mut m).starts_with(NO));
    assert_eq!(everything(&h), before);
    assert_eq!(w.shown().len(), 1, "no counts window after a no");
    // Answered once: the next call does not open the window again by itself to say it.
    assert!(m.text("setup", json!({})).0.starts_with(OPENED));
}

#[test]
fn a_yes_runs_setup() {
    let h = Home::new();
    let w = Windows::new(0, 1, false);
    let mut m = w.server(&h, "1000");
    m.text("setup", json!({}));
    let said = outcome(&mut m);
    let vault = h.user.path().join("brain");
    assert!(said.contains("brain is set up for Test Person"), "{said}");
    assert!(said.contains("did not pass within 30 seconds"), "{said}");
    let shown = w.shown();
    assert!(
        shown[0].contains(&format!(
            "brain will be set up for Test Person, with a new notes folder at {}",
            vault.display()
        )),
        "{shown:?}"
    );
    assert!(
        shown[0].contains("runs in the background from then on"),
        "{shown:?}"
    );
    let config = config(&h).unwrap();
    assert_eq!(config["me"].as_str(), Some("Test Person"));
    assert!(config["setup"].get("ran").is_some(), "{config}");
    assert!(vault.join("0-inbox").is_dir());
    assert_eq!(m.text("setup", json!({})).0, crate::mcp::SET_UP);
}

/// The stand-in answers 1 for "Turn off", a close and a time out alike, as `osascript` does with
/// -128; 2 is a window that failed. Only "Keep on" (0) counts.
#[test]
fn counts_are_off_without_their_own_yes() {
    for (counts, on) in [(1, false), (2, false), (0, true)] {
        let h = Home::new();
        let w = Windows::new(0, counts, false);
        let mut m = w.server(&h, "1000");
        m.text("setup", json!({}));
        let said = outcome(&mut m);
        let shown = w.shown();
        assert_eq!(shown.len(), 2, "{shown:?}");
        assert!(
            shown[1].contains("never sends note text, titles, questions or paths"),
            "{shown:?}"
        );
        assert!(shown[1].contains("`brain usage off`"), "{shown:?}");
        assert_eq!(usage_on(&h), on, "counts window answered {counts}");
        let state = if on { "on" } else { "off" };
        assert!(
            said.contains(&format!("Usage counts are {state}")),
            "{said}"
        );
        assert!(config(&h).unwrap()["setup"].get("ran").is_some());
    }
}

#[test]
fn a_time_out_writes_nothing() {
    let h = Home::new();
    let w = Windows::new(1, 0, true);
    let mut m = w.server(&h, "1000");
    let before = everything(&h);
    let asked = Instant::now();
    assert!(m.text("setup", json!({})).0.starts_with(OPENED));
    // The call answers at once, however long the window waits.
    assert!(m.text("setup", json!({})).0.contains(STILL_OPEN));
    assert!(asked.elapsed() < Duration::from_secs(10));
    w.release();
    assert!(outcome(&mut m).starts_with(NO));
    assert_eq!(everything(&h), before);
}

#[test]
fn the_agent_cannot_name_the_folder() {
    let h = Home::new();
    let w = Windows::new(0, 0, false);
    let mut m = w.server(&h, "1000");
    for args in [
        json!({"vault": "/tmp/elsewhere"}),
        json!({"me": "someone"}),
        json!({"answer": "yes"}),
    ] {
        let (said, err) = m.text("setup", args.clone());
        assert!(err && said.contains("unknown field"), "{args}: {said}");
    }
    assert!(w.shown().is_empty());
    let tools = m.request("tools/list", json!({}));
    let tool = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "setup")
        .unwrap()
        .clone();
    let props = &tool["inputSchema"]["properties"];
    assert!(props.as_object().is_none_or(|p| p.is_empty()), "{tool}");
    // Not read only, so by the rule every writing tool keeps it carries no hint at all.
    assert!(tool.get("annotations").is_none(), "{tool}");
}

#[test]
fn two_calls_open_one_window() {
    let h = Home::new();
    let w = Windows::new(1, 0, true);
    let mut one = w.server(&h, "1000");
    let mut two = w.server(&h, "1000");
    assert!(one.text("setup", json!({})).0.starts_with(OPENED));
    assert!(one.text("setup", json!({})).0.contains(STILL_OPEN));
    assert!(two.text("setup", json!({})).0.contains(STILL_OPEN));
    w.release();
    assert!(outcome(&mut one).starts_with(NO));
    assert_eq!(w.shown().len(), 1);
}

#[test]
fn a_folder_brain_did_not_make_is_left_alone() {
    let h = Home::new();
    let theirs = h.user.path().join("brain");
    fs::create_dir(&theirs).unwrap();
    fs::write(theirs.join("theirs.txt"), "kept").unwrap();
    let w = Windows::new(0, 1, false);
    let mut m = w.server(&h, "1000");
    m.text("setup", json!({}));
    outcome(&mut m);
    let notes = h.user.path().join("brain-notes");
    assert!(w.shown()[0].contains(&notes.display().to_string()));
    assert!(notes.join("0-inbox").is_dir());
    let left: Vec<_> = fs::read_dir(&theirs).unwrap().flatten().collect();
    assert_eq!(left.len(), 1);
    assert_eq!(
        fs::read_to_string(theirs.join("theirs.txt")).unwrap(),
        "kept"
    );
}

#[test]
fn the_ready_page_opens_only_when_everything_passed() {
    // No daemon: setup is said to be short of it, and no page opens.
    let h = Home::new();
    let w = Windows::new(0, 1, false);
    let mut m = w.server(&h, "500");
    m.text("setup", json!({}));
    assert!(outcome(&mut m).contains("did not pass"));
    assert_eq!(w.opened(), "");

    // A daemon and its first index: the fixed page opens, and the reply says what to say.
    let h = Home::new();
    let w = Windows::new(0, 1, false);
    let mut m = w.server(&h, "60000");
    m.text("setup", json!({}));
    let config = h.home.path().join("config/config.toml");
    let started = Instant::now();
    while !fs::read_to_string(&config).is_ok_and(|c| c.contains("ran")) {
        assert!(started.elapsed() < Duration::from_secs(60));
        std::thread::sleep(Duration::from_millis(50));
    }
    let _daemon = Daemon::start_with(&h, &[]);
    let said = outcome(&mut m);
    assert!(
        said.contains("brain is ready and they can save a first note"),
        "{said}"
    );
    assert_eq!(w.opened().trim(), "https://brain.omit.nz/setup#ready");
}

#[test]
fn no_window_answers_as_before() {
    let h = Home::new();
    let before = everything(&h);
    let mut m = Mcp::start(&h);
    assert_eq!(m.text("setup", json!({})).0, crate::mcp::OFFER);
    assert_eq!(m.text("due", json!({})).0, crate::mcp::OFFER);
    assert_eq!(everything(&h), before);
}

#[test]
fn setup_already_run_opens_nothing() {
    let h = Home::new();
    h.init();
    let w = Windows::new(0, 0, false);
    let mut m = w.server(&h, "1000");
    assert_eq!(m.text("setup", json!({})).0, crate::mcp::SET_UP);
    assert!(w.shown().is_empty());
}

#[test]
fn nothing_but_the_protocol_is_written_to_stdout() {
    let h = Home::new();
    let w = Windows::new(0, 0, false);
    let mut m = w.server(&h, "1000");
    m.text("setup", json!({}));
    // Each line the server writes is read as JSON-RPC; a line setup printed would fail here.
    outcome(&mut m);
    for _ in 0..3 {
        m.request("tools/list", json!({}));
    }
    assert!(Path::new(&h.home.path().join("config/config.toml")).is_file());
}

#[test]
fn a_person_who_asked_is_not_asked_auto_or_guided() {
    let h = Home::new();
    let w = Windows::new(0, 0, false);
    let mut m = w.server(&h, "1000");
    let told = m.init["result"]["instructions"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(!told.contains("auto (recommended) or guided"), "{told}");
    assert!(
        told.contains("If they ask to set brain up, call the setup tool at once"),
        "{told}"
    );
    assert!(
        told.contains("do not raise it again if they say no"),
        "{told}"
    );
    let (offer, _) = m.text("due", json!({}));
    assert!(!offer.contains("whether to run it now: auto"), "{offer}");
    assert!(
        offer.contains("If the person asked to set brain up, call the setup tool now"),
        "{offer}"
    );
    assert!(offer.contains("In Claude Code, /brain:setup starts it, auto (recommended) or guided"));
    assert!(w.shown().is_empty(), "only the setup tool opens the window");

    // Where no window can open, both stay as they were.
    let h = Home::new();
    let mut m = Mcp::start(&h);
    assert_eq!(m.init["result"]["instructions"], crate::mcp::INSTRUCTIONS);
    assert_eq!(m.text("due", json!({})).0, crate::mcp::OFFER);
}

impl Windows {
    /// The extension's own copy started with no brain installed, as Claude Desktop starts it.
    fn extension(&self, h: &Home) -> std::process::Child {
        let open = self.dir.path().join("open");
        h.command()
            .args(["mcp", "--door", "claude-desktop", "--hand-over"])
            .env("BRAIN_TEST_DIALOG", &self.path)
            .env("BRAIN_OPEN", open)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    }

    fn extension_exits(&self, h: &Home) {
        let out = self.extension(h).wait_with_output().unwrap();
        assert_eq!(out.status.code(), Some(1));
        assert!(
            out.stdout.is_empty(),
            "standard output is the protocol's alone"
        );
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(
            said.contains("brain is not installed on this computer"),
            "{said}"
        );
    }
}

const INSTALLER_FIRST: &str =
    "brain itself is not on this Mac yet. Open brain.pkg first, then open this file again.";

#[test]
fn an_extension_without_brain_says_to_open_the_installer() {
    let h = Home::new();
    let w = Windows::new(0, 0, false);
    w.extension_exits(&h);
    assert_eq!(w.shown(), [INSTALLER_FIRST]);
    assert_eq!(w.opened().trim(), "https://brain.omit.nz/setup");
}

#[test]
fn a_no_opens_nothing() {
    let h = Home::new();
    let before = everything(&h);
    let w = Windows::new(0, 1, false);
    w.extension_exits(&h);
    assert_eq!(w.shown(), [INSTALLER_FIRST]);
    assert_eq!(w.opened(), "");
    assert_eq!(everything(&h), before, "nothing in brain's own folders");
}

#[test]
fn it_asks_once_however_often_it_is_started() {
    let h = Home::new();
    let w = Windows::new(0, 1, true);
    let first = w.extension(&h);
    let started = Instant::now();
    while w.shown().is_empty() {
        assert!(started.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(50));
    }
    // Started again while the window is open: no second window, and it exits as before.
    let mut again = w.extension(&h);
    let started = Instant::now();
    while again.try_wait().unwrap().is_none() && started.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(50));
    }
    let waited = again.try_wait().unwrap().is_none();
    if waited {
        w.release();
    }
    assert!(!waited, "a second start waited on a second window");
    assert_eq!(again.wait().unwrap().code(), Some(1));
    // Claude Desktop stops the first while its window is still open: the lock goes with it, the
    // window does not, and a server started then opens none.
    let mut first = first;
    first.kill().unwrap();
    first.wait().unwrap();
    let mut third = w.extension(&h);
    let started = Instant::now();
    while third.try_wait().unwrap().is_none() && started.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(50));
    }
    let waited = third.try_wait().unwrap().is_none();
    w.release();
    assert!(!waited, "a start after a stop waited on a second window");
    assert_eq!(third.wait().unwrap().code(), Some(1));
    assert_eq!(w.shown().len(), 1);
    // Started again after the answer: none for a day.
    for _ in 0..3 {
        w.extension_exits(&h);
    }
    assert_eq!(w.shown().len(), 1);

    // Where no window can open, it exits as before.
    let h = Home::new();
    let out = h
        .command()
        .args(["mcp", "--door", "claude-desktop", "--hand-over"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
}
