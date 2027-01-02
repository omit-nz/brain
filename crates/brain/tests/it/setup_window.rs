//! The setup tool's window, on Claude Desktop's door before any config: a person's yes on their
//! own screen sets brain up; nothing else does. The window runs in a process of its own, so these
//! tests read what it leaves rather than wait on the server.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use serde_json::json;

use crate::Home;
use crate::daemon::Daemon;
use crate::mcp::{Mcp, snapshot};

const OPENED: &str = "A window on their screen asks whether to set up brain.";
const STILL_OPEN: &str = "is still open on their screen";
const SETTING_UP: &str = "They said yes in the window, and brain is setting itself up now.";
const NO: &str = "They did not set brain up, and nothing was written";
const INSTALLER_FIRST: &str =
    "brain itself is not on this Mac yet. Open brain.pkg first, then open this file again.";

/// Stand-ins for the windows: each notes its process group, then the text it shows, answers the
/// setup window `setup` and any other `counts` (0 a yes, 1 a no, 2 a window that failed), and
/// waits for `release` before it answers a window whose button is `hold` (`*` for all). It gives
/// up waiting once the test is gone, so no window is left behind. The window processes keep their
/// files in a temporary folder of the test's own.
struct Windows {
    path: String,
    dir: tempfile::TempDir,
}

impl Windows {
    fn new(setup: u8, counts: u8, hold: &str) -> Windows {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("tmp")).unwrap();
        let d = dir.path().display();
        let script = format!(
            "#!/bin/sh\nps -o pgid= -p $$ | tr -d ' ' >> '{d}/pgid'\n\
             printf '%s\\n---\\n' \"$2\" >> '{d}/shown'\n\
             if [ '{hold}' = '*' ] || [ '{hold}' = \"$3\" ]; then\n\
             until [ -e '{d}/release' ] || [ ! -d '{d}/tmp' ]; do sleep 0.1; done; fi\n\
             if [ \"$3\" = 'Set up brain' ]; then exit {setup}; fi\nexit {counts}\n"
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

    fn until_shown(&self, n: usize) {
        let started = Instant::now();
        while self.shown().len() < n {
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "{:?}",
                self.shown()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// The file a window process left in the temporary folder whose name starts `prefix`.
    fn temp(&self, prefix: &str) -> Option<PathBuf> {
        fs::read_dir(self.dir.path().join("tmp"))
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| p.file_name().unwrap().to_string_lossy().starts_with(prefix))
    }

    fn env(&self, h: &Home, wait_ms: &str) -> Vec<(String, String)> {
        let git = h.user.path().join(".gitconfig");
        if !git.exists() {
            fs::write(&git, "[user]\nname = Test Person\n").unwrap();
        }
        let s = |p: &Path| p.to_str().unwrap().to_string();
        vec![
            ("BRAIN_TEST_DIALOG".into(), self.path.clone()),
            ("BRAIN_OPEN".into(), s(&self.dir.path().join("open"))),
            ("GIT_CONFIG_GLOBAL".into(), s(&git)),
            ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
            ("BRAIN_TEST_SETUP_WAIT_MS".into(), wait_ms.into()),
            ("TMPDIR".into(), s(&self.dir.path().join("tmp"))),
        ]
    }

    fn server_on(&self, h: &Home, door: &str, wait_ms: &str, more: &[(&str, &str)]) -> Mcp {
        let env = self.env(h, wait_ms);
        let mut all: Vec<(&str, &str)> = env.iter().map(|(k, v)| (&**k, &**v)).collect();
        all.extend_from_slice(more);
        Mcp::through(h, door, &all, &[])
    }

    fn server(&self, h: &Home, wait_ms: &str) -> Mcp {
        self.server_on(h, "claude-desktop", wait_ms, &[])
    }

    /// The extension's own copy started with no brain installed, as Claude Desktop starts it.
    fn extension(&self, h: &Home) -> std::process::Child {
        h.command()
            .args(["mcp", "--door", "claude-desktop", "--hand-over"])
            .envs(self.env(h, "1000"))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    }

    /// Started and exited at once, as before, with nothing on standard output.
    fn extension_exits(&self, h: &Home) {
        let started = Instant::now();
        let out = self.extension(h).wait_with_output().unwrap();
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "it waited on its window"
        );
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

/// Calls setup until it says what came of the window.
fn outcome(m: &mut Mcp) -> String {
    outcome_marked(m).0
}

/// `outcome`, with whether it came back as a failure of the tool.
fn outcome_marked(m: &mut Mcp) -> (String, bool) {
    let started = Instant::now();
    loop {
        let (said, failed) = m.text("setup", json!({}));
        if !said.starts_with(OPENED) && !said.contains(STILL_OPEN) && !said.starts_with(SETTING_UP)
        {
            return (said, failed);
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

/// The time now, as the file system gives it to a file written now.
fn now() -> SystemTime {
    let file = tempfile::NamedTempFile::new().unwrap();
    file.as_file().metadata().unwrap().modified().unwrap()
}

/// Sets `path` as written `ago` before now.
fn set_age(path: &Path, ago: Duration) {
    set_time(path, now() - ago);
}

fn set_time(path: &Path, at: SystemTime) {
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_modified(at).unwrap();
}

/// Waits until the window process has let go of the lock in the temporary folder whose name
/// starts `prefix`.
fn until_free(w: &Windows, prefix: &str) {
    let lock = left(w, prefix);
    let started = Instant::now();
    while brain_platform::fs::Lock::is_held(&lock) {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "{prefix} still held"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The file a window process left in the temporary folder whose name starts `prefix`, once it
/// is there.
fn left(w: &Windows, prefix: &str) -> PathBuf {
    let started = Instant::now();
    loop {
        if let Some(path) = w.temp(prefix) {
            return path;
        }
        assert!(started.elapsed() < Duration::from_secs(30), "no {prefix}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_no_writes_nothing() {
    let h = Home::new();
    let w = Windows::new(1, 0, "");
    let mut m = w.server(&h, "1000");
    let before = everything(&h);
    assert!(m.text("setup", json!({})).0.starts_with(OPENED));
    let said_no = outcome(&mut m);
    assert!(said_no.starts_with(NO), "{said_no}");
    assert_eq!(everything(&h), before);
    assert_eq!(w.shown().len(), 1, "no counts window after a no");
    // The no ends with a way on, for a person who asked again since.
    assert!(
        said_no.ends_with(
            "Do not open the window again unless they ask. If they have asked again since they \
             closed it, call setup once more."
        ),
        "{said_no}"
    );
    // The no is said once, and nothing holds it: asked again, the tool opens the window again, as
    // the setup page tells a person who clicked Not now to say "set up brain" again.
    assert!(m.text("setup", json!({})).0.starts_with(OPENED));
}

#[test]
fn a_yes_runs_setup() {
    let h = Home::new();
    let w = Windows::new(0, 1, "");
    let mut m = w.server(&h, "1000");
    m.text("setup", json!({}));
    let said = outcome(&mut m);
    let vault = h.user.path().join("brain");
    assert!(said.contains("brain is set up for Test Person"), "{said}");
    let config = config(&h).unwrap();
    assert_eq!(config["me"].as_str(), Some("Test Person"));
    assert!(config["setup"].get("ran").is_some(), "{config}");
    assert!(vault.join("0-inbox").is_dir());
    assert_eq!(m.text("setup", json!({})).0, crate::mcp::SET_UP);
}

#[test]
fn setup_gets_the_name_and_folder_shown() {
    let h = Home::new();
    let w = Windows::new(0, 1, "");
    let mut m = w.server(&h, "1000");
    m.text("setup", json!({}));
    outcome(&mut m);
    let vault = h.user.path().join("brain");
    let shown = &w.shown()[0];
    assert_eq!(
        shown,
        &format!(
            "brain will be set up for Test Person, with its notes folder at {}, and runs in \
             the background from then on.",
            vault.display()
        )
    );
    let config = config(&h).unwrap();
    assert_eq!(config["me"].as_str(), Some("Test Person"));
    let set = PathBuf::from(config["vault"].as_str().unwrap());
    assert_eq!(set.canonicalize().unwrap(), vault.canonicalize().unwrap());
}

#[test]
fn a_yes_reads_no_sessions_and_follows_no_memory() {
    let h = Home::new();
    // Claude Code's own folder, with a session and an auto-memory, so a yes to either would show.
    let project = h.user.path().join(".claude/projects/-home-someone-work");
    fs::create_dir_all(project.join("memory")).unwrap();
    fs::write(project.join("memory/MEMORY.md"), "- an invented memory\n").unwrap();
    fs::write(
        project.join("00000000-0000-0000-0000-000000000000.jsonl"),
        "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"an invented question\"}}\n",
    )
    .unwrap();
    let w = Windows::new(0, 1, "");
    let mut m = w.server(&h, "1000");
    m.text("setup", json!({}));
    outcome(&mut m);
    let config = config(&h).unwrap();
    let memory = config.get("memory");
    assert!(memory.and_then(|m| m.get("projects")).is_none(), "{config}");
    assert_eq!(
        memory.and_then(|m| m.get("off")).and_then(|o| o.as_bool()),
        Some(true),
        "{config}"
    );
    let status = h.run(&["status", "--json"]);
    let status: serde_json::Value = serde_json::from_str(&status).unwrap();
    assert_eq!(status["sessions"]["reading"], "off", "{status}");
}

/// The stand-in answers 1 for "Turn off", a close and a time out alike, as `osascript` does with
/// -128; 2 is a window that failed. Only "Keep on" (0) counts.
#[test]
fn counts_are_off_without_their_own_yes() {
    for (counts, on) in [(1, false), (2, false), (0, true)] {
        let h = Home::new();
        let w = Windows::new(0, counts, "");
        let mut m = w.server(&h, "1000");
        m.text("setup", json!({}));
        let said = outcome(&mut m);
        let shown = w.shown();
        assert_eq!(shown.len(), 2, "{shown:?}");
        assert!(
            shown[1].contains("never sends note text, titles, questions or paths"),
            "{shown:?}"
        );
        assert_eq!(usage_on(&h), on, "counts window answered {counts}");
        let state = if on { "on" } else { "off" };
        assert!(
            said.contains(&format!("Usage counts are {state}.")),
            "{said}"
        );
    }
}

#[test]
fn it_says_setting_up_after_the_last_answer() {
    let h = Home::new();
    let w = Windows::new(0, 1, "Keep on");
    let mut m = w.server(&h, "4000");
    m.text("setup", json!({}));
    w.until_shown(2);
    assert!(m.text("setup", json!({})).0.contains(STILL_OPEN));
    w.release();
    let mut seen = Vec::new();
    let said = loop {
        let (said, _) = m.text("setup", json!({}));
        if !said.contains(STILL_OPEN) && !said.starts_with(SETTING_UP) {
            break said;
        }
        seen.push(said);
        std::thread::sleep(Duration::from_millis(100));
    };
    let first = seen.iter().position(|s| s.starts_with(SETTING_UP));
    assert!(first.is_some(), "{seen:?}");
    assert!(
        seen[first.unwrap()..]
            .iter()
            .all(|s| s.starts_with(SETTING_UP)),
        "{seen:?}"
    );
    assert!(said.contains("brain is set up"), "{said}");
}

#[test]
fn the_agent_cannot_name_the_folder() {
    let h = Home::new();
    let w = Windows::new(0, 0, "");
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
    let w = Windows::new(1, 0, "*");
    let mut one = w.server(&h, "1000");
    let mut two = w.server(&h, "1000");
    assert!(one.text("setup", json!({})).0.starts_with(OPENED));
    assert!(one.text("setup", json!({})).0.contains(STILL_OPEN));
    assert!(two.text("setup", json!({})).0.contains(STILL_OPEN));
    w.until_shown(1);
    assert!(two.text("setup", json!({})).0.contains(STILL_OPEN));
    w.release();
    assert!(outcome(&mut one).starts_with(NO));
    assert_eq!(w.shown().len(), 1);
}

#[test]
fn one_window_after_a_server_restart() {
    let h = Home::new();
    let w = Windows::new(1, 0, "*");
    let mut m = w.server(&h, "1000");
    assert!(m.text("setup", json!({})).0.starts_with(OPENED));
    w.until_shown(1);
    // Past the time a starting process is given: the lock alone says the window is open.
    set_age(
        &left(&w, "brain-setup-window.state-"),
        Duration::from_secs(60),
    );
    assert!(m.text("setup", json!({})).0.contains(STILL_OPEN));
    drop(m);
    let mut again = w.server(&h, "1000");
    assert!(again.text("setup", json!({})).0.contains(STILL_OPEN));
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(w.shown().len(), 1);
    w.release();
    assert!(outcome(&mut again).starts_with(NO));
    assert_eq!(w.shown().len(), 1);
}

#[test]
fn a_yes_counts_after_the_server_ended() {
    let h = Home::new();
    let w = Windows::new(0, 1, "Set up brain");
    let mut m = w.server(&h, "1000");
    m.text("setup", json!({}));
    w.until_shown(1);
    drop(m);
    w.release();
    let started = Instant::now();
    while !config(&h).is_some_and(|c| c.get("setup").is_some_and(|s| s.get("ran").is_some())) {
        assert!(started.elapsed() < Duration::from_secs(60));
        std::thread::sleep(Duration::from_millis(100));
    }
    let mut again = w.server(&h, "1000");
    let said = outcome(&mut again);
    assert!(said.contains("brain is set up for Test Person"), "{said}");
}

#[test]
fn a_setup_made_meanwhile_is_left_alone() {
    let h = Home::new();
    let w = Windows::new(0, 1, "Keep on");
    let mut m = w.server(&h, "1000");
    m.text("setup", json!({}));
    w.until_shown(2);
    h.init_without_setup();
    let before = fs::read_to_string(h.home.path().join("config/config.toml")).unwrap();
    w.release();
    let said = outcome(&mut m);
    assert!(
        said.contains("set up another way while the window was open"),
        "{said}"
    );
    let after = fs::read_to_string(h.home.path().join("config/config.toml")).unwrap();
    assert_eq!(after, before, "setup did not run over it");
    assert!(!h.user.path().join("brain").exists());
}

#[test]
fn a_setup_that_fails_says_so() {
    let h = Home::new();
    let w = Windows::new(0, 1, "Set up brain");
    let mut m = w.server(&h, "1000");
    m.text("setup", json!({}));
    w.until_shown(1);
    // The folder the window names gets a note of the person's before they answer.
    let vault = h.user.path().join("brain");
    fs::create_dir(&vault).unwrap();
    fs::write(vault.join("theirs.md"), "their own words\n").unwrap();
    w.release();
    let said = outcome(&mut m);
    assert!(said.starts_with("brain setup did not finish: "), "{said}");
    assert!(config(&h).is_none());
}

#[test]
fn a_window_that_fails_says_so() {
    let h = Home::new();
    let w = Windows::new(2, 0, "");
    let mut m = w.server(&h, "1000");
    let before = everything(&h);
    m.text("setup", json!({}));
    let (said, failed) = outcome_marked(&mut m);
    assert!(failed, "a failure of the tool: {said}");
    assert!(
        said.starts_with("brain could not show its window on their screen ("),
        "{said}"
    );
    assert!(said.contains("so nothing was written"), "{said}");
    assert_eq!(everything(&h), before);

    // What the window said is cut and cleaned as any failure is.
    let h = Home::new();
    let w = Windows::new(2, 0, "");
    fs::write(
        &w.path,
        format!(
            "#!/bin/sh\nprintf '%s' '{}' >&2\nexit 2\n",
            "<x> ".repeat(5_000)
        ),
    )
    .unwrap();
    let mut m = w.server(&h, "1000");
    m.text("setup", json!({}));
    let (said, failed) = outcome_marked(&mut m);
    assert!(failed, "{said}");
    assert!(said.len() <= 2_000, "{}", said.len());
    assert!(
        said.starts_with("brain could not show its window on their screen ("),
        "{said}"
    );
    assert!(!said.contains("<x>"), "{said}");
}

/// A window process that cannot start leaves no state saying one is starting, so the next call
/// tries again and does not say a window is open.
#[test]
fn a_window_that_cannot_start_is_said_and_not_held() {
    let h = Home::new();
    let w = Windows::new(1, 0, "");
    let copy = w.dir.path().join("brain-copy");
    fs::copy(crate::built(), &copy).unwrap();
    let env = w.env(&h, "1000");
    let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (&**k, &**v)).collect();
    let mut m = Mcp::from_exe(&copy, &h, "claude-desktop", &env, &[]);
    // Gone from under the server, so it cannot start itself again.
    fs::remove_file(&copy).unwrap();
    for _ in 0..2 {
        let (said, failed) = m.text("setup", json!({}));
        assert!(failed, "{said}");
        assert!(
            said.starts_with("brain could not open its setup window ("),
            "{said}"
        );
    }
    assert!(w.temp("brain-setup-window.state-").is_none());
    assert!(w.shown().is_empty());
}

#[test]
fn an_old_outcome_is_dropped() {
    let h = Home::new();
    let w = Windows::new(1, 0, "");
    let mut m = w.server(&h, "1000");
    m.text("setup", json!({}));
    let started = Instant::now();
    let left = loop {
        if let Some(path) = w.temp("brain-setup-window.outcome-") {
            break path;
        }
        assert!(started.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(50));
    };
    set_age(&left, Duration::from_secs(11 * 60));
    // Not said: a new window opens instead.
    assert!(m.text("setup", json!({})).0.starts_with(OPENED));
    w.until_shown(2);
}

#[test]
fn a_daemon_that_did_not_start_names_no_command() {
    let h = Home::new();
    let w = Windows::new(0, 1, "");
    let mut m = w.server(&h, "500");
    m.text("setup", json!({}));
    let said = outcome(&mut m);
    assert!(said.contains("background updating did not start"), "{said}");
    assert!(
        said.contains(
            "on their yes call turn_updating_on with agreed true, on their no call it with \
             agreed false, and do not ask again."
        ),
        "{said}"
    );
    assert!(!said.contains("`brain"), "{said}");
    assert!(!said.contains("Terminal"), "{said}");
    assert_eq!(w.opened(), "");
}

/// Where `brain start` would be refused no daemon can come, so `brain status` is never asked for
/// one: its gate, which it renames as it gets there, stays as it was. The window promises none.
/// Three refusals: a home folder that is not the account's own, a login item of another brain,
/// and one that cannot be read, which nothing says is another brain's.
#[cfg(target_os = "macos")]
#[test]
fn a_brain_that_may_not_change_the_daemon_neither_waits_nor_offers() {
    const NOT_OURS: &str = "The background updating on this computer is not this brain's to turn \
                            on, so it was left as it is.";
    const NOT_FROM_HERE: &str = "brain could not turn its background updating on from here.";
    let account = tempfile::tempdir().unwrap();
    for (item, why, logged) in [
        ("none", NOT_FROM_HERE, "and this account's home folder is "),
        ("theirs", NOT_OURS, "belongs to another brain"),
        ("unreadable", NOT_FROM_HERE, "nz.omit.brain.plist: "),
    ] {
        let h = Home::new();
        let w = Windows::new(0, 1, "");
        let gate = w.dir.path().join("status");
        fs::write(&gate, "").unwrap();
        let mut more = vec![("BRAIN_TEST_STATUS_MARK_GATE", gate.to_str().unwrap())];
        let agents = h.user.path().join("Library/LaunchAgents");
        let agent = agents.join("nz.omit.brain.plist");
        fs::create_dir_all(&agents).unwrap();
        match item {
            "none" => more.push(("BRAIN_TEST_ACCOUNT_HOME", account.path().to_str().unwrap())),
            "theirs" => fs::write(&agent, "theirs").unwrap(),
            _ => fs::create_dir(&agent).unwrap(),
        }
        let mut m = w.server_on(&h, "claude-desktop", "30000", &more);
        m.text("setup", json!({}));
        let started = Instant::now();
        while w.temp("brain-setup-window.outcome").is_none() {
            assert!(gate.exists(), "it waits for a daemon that cannot start");
            assert!(started.elapsed() < Duration::from_secs(120));
            std::thread::sleep(Duration::from_millis(50));
        }
        let (said, failed) = outcome_marked(&mut m);
        assert!(gate.exists());
        assert!(!failed, "{said}");
        assert_eq!(
            said,
            format!(
                "brain is set up for Test Person. Usage counts are off. {why} Say so in plain \
                 words, do not start it yourself, give no command, and do not try again to turn \
                 it on unless they ask for it."
            )
        );
        assert_eq!(w.opened(), "");
        assert_eq!(
            w.shown()[0],
            format!(
                "brain will be set up for Test Person, with its notes folder at {}.",
                h.user.path().join("brain").display()
            )
        );
        let log = fs::read_to_string(h.home.path().join("mcp.err")).unwrap();
        assert_eq!(log.matches(logged).count(), 1, "{log}");
    }
}

/// A daemon run by hand in such a brain is one like any other: the index is what is left to say.
#[cfg(target_os = "macos")]
#[test]
fn a_daemon_run_by_hand_is_found_where_none_may_be_started() {
    use brain_index::files::{DAEMON_LOCK, WRITER_LOCK};
    use brain_platform::fs::Lock;
    let account = tempfile::tempdir().unwrap();
    let h = crate::mcp::indexed(&[("a.md", "orchard pruning plan\n")]);
    fs::remove_file(h.home.path().join("config/config.toml")).unwrap();
    let data = h.home.path().join("data");
    let _writer = Lock::acquire(&data.join(WRITER_LOCK)).unwrap();
    let _daemon = Lock::acquire(&data.join(DAEMON_LOCK)).unwrap();
    let w = Windows::new(0, 1, "");
    let more = [("BRAIN_TEST_ACCOUNT_HOME", account.path().to_str().unwrap())];
    let mut m = w.server_on(&h, "claude-desktop", "0", &more);
    m.text("setup", json!({}));
    let said = outcome(&mut m);
    assert!(said.contains("its background updating runs"), "{said}");
}

#[test]
fn an_unusable_name_is_not_shown() {
    let bad = "Test\u{202e}Person";
    let h = Home::new();
    fs::write(
        h.user.path().join(".gitconfig"),
        format!("[user]\nname = {bad}\n"),
    )
    .unwrap();
    let w = Windows::new(0, 1, "");
    let mut m = w.server_on(&h, "claude-desktop", "1000", &[("USER", "no-such-account")]);
    let (said, _) = m.text("setup", json!({}));
    // The account's full name stands in where it has one; this one has none.
    if said.starts_with(OPENED) {
        outcome(&mut m);
        assert!(!w.shown()[0].contains('\u{202e}'), "{:?}", w.shown());
    } else {
        assert!(said.contains("found no name on this computer"), "{said}");
        assert!(w.shown().is_empty());
    }
    // A home folder whose path holds one is refused the same way.
    let h = Home::new();
    let home = h.user.path().join("a\u{202e}b");
    fs::create_dir(&home).unwrap();
    let w = Windows::new(0, 1, "");
    let mut m = w.server_on(
        &h,
        "claude-desktop",
        "1000",
        &[("HOME", home.to_str().unwrap())],
    );
    let (said, _) = m.text("setup", json!({}));
    assert!(said.contains("cannot choose a notes folder"), "{said}");
    assert!(w.shown().is_empty());
}

#[test]
fn a_folder_brain_did_not_make_is_left_alone() {
    let h = Home::new();
    let theirs = h.user.path().join("brain");
    fs::create_dir(&theirs).unwrap();
    fs::write(theirs.join("theirs.txt"), "kept").unwrap();
    let w = Windows::new(0, 1, "");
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
    let w = Windows::new(0, 1, "");
    let mut m = w.server(&h, "500");
    m.text("setup", json!({}));
    assert!(outcome(&mut m).contains("did not start"));
    assert_eq!(w.opened(), "");

    // A daemon and its first index: the fixed page opens, and the reply says what to say.
    let h = Home::new();
    let w = Windows::new(0, 1, "");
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

/// The status read is the real one: over an index that holds another folder's notes it carries the
/// `index` key while its search indexes stay built, so no page opens and the reply says why. The
/// locks a daemon holds are held here, so setup and the status find one running and nothing
/// rebuilds the index.
#[test]
fn an_index_of_another_folder_is_said_from_the_real_status() {
    use brain_index::files::{DAEMON_LOCK, WRITER_LOCK};
    use brain_platform::fs::Lock;
    let h = crate::mcp::indexed(&[("a.md", "orchard pruning plan\n")]);
    fs::remove_file(h.home.path().join("config/config.toml")).unwrap();
    let data = h.home.path().join("data");
    let _writer = Lock::acquire(&data.join(WRITER_LOCK)).unwrap();
    let _daemon = Lock::acquire(&data.join(DAEMON_LOCK)).unwrap();
    let w = Windows::new(0, 1, "");
    let mut m = w.server(&h, "0");
    m.text("setup", json!({}));
    let (said, failed) = outcome_marked(&mut m);
    let status = h.json(&["status", "--json"]);
    assert!(!failed, "{said}");
    assert_eq!(status["daemon"], true, "{status}");
    assert!(status["index"].is_string(), "{status}");
    assert_eq!(status["search_indexes_built"], true, "{status}");
    assert!(
        said.contains(
            "its background updating runs, but its index still holds the notes of another folder \
             and is being rebuilt, so answers from their notes may take a few minutes."
        ),
        "{said}\n{status}"
    );
    assert_eq!(w.opened(), "");
}

/// A daemon between tries of a start that fails holds its own lock alone. It is there, so nothing is
/// offered to be turned on.
#[test]
fn a_daemon_that_has_not_started_is_not_offered_to_be_turned_on() {
    let h = crate::mcp::indexed(&[("a.md", "orchard pruning plan\n")]);
    fs::remove_file(h.home.path().join("config/config.toml")).unwrap();
    let lock = h.home.path().join("data/daemon.lock");
    let _daemon = brain_platform::fs::Lock::acquire(&lock).unwrap();
    let w = Windows::new(0, 1, "");
    let mut m = w.server(&h, "0");
    m.text("setup", json!({}));
    let (said, failed) = outcome_marked(&mut m);
    assert!(!failed, "{said}");
    assert!(said.contains("tries again by itself"), "{said}");
    assert!(!said.contains("turn_updating_on"), "{said}");
    assert_eq!(w.opened(), "");
}

/// Claude Code's door and the default one, on a computer that can open a window: as on main.
#[test]
fn another_door_opens_no_window() {
    for door in ["claude-code", "other"] {
        let h = Home::new();
        let w = Windows::new(0, 0, "");
        let mut m = w.server_on(&h, door, "1000", &[]);
        assert_eq!(m.text("setup", json!({})).0, crate::mcp::OFFER, "{door}");
        assert_eq!(m.text("due", json!({})).0, crate::mcp::OFFER, "{door}");
        assert_eq!(
            m.init["result"]["instructions"],
            crate::mcp::INSTRUCTIONS,
            "{door}"
        );
        std::thread::sleep(Duration::from_millis(300));
        assert!(w.shown().is_empty(), "{door}");
    }
}

const QUIET: &str = "brain is not set up yet. If the person asks to set brain up, call the setup tool; do not bring it up yourself.";

/// The offer once a Claude Code session has started: the hook took it, which snoozed it, so the
/// door where the window opens gives the quiet line, with no reminder ever switched off.
#[test]
fn an_offer_the_hook_took_is_quiet_where_the_window_opens() {
    use std::io::Write;
    let h = Home::new();
    let mut hook = h
        .command()
        .args(["hook", "session-start"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let _ = hook
        .stdin
        .take()
        .unwrap()
        .write_all(br#"{"session_id":"s-1"}"#);
    let out = hook.wait_with_output().unwrap();
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("brain's setup has not run"),
        "the hook made the offer"
    );
    let w = Windows::new(0, 0, "");
    let mut m = w.server(&h, "1000");
    assert_eq!(m.text("due", json!({})).0, QUIET);
}

/// Reminders off or snoozed: the door where the window opens gives no command and does not ask,
/// and another door keeps its words.
#[test]
fn a_quiet_offer_gives_no_command_where_the_window_opens() {
    for state in [
        r#"{"reminders_off":true}"#,
        r#"{"snoozed_until":"2999-01-01T00:00:00Z"}"#,
    ] {
        for (door, says) in [
            ("claude-desktop", QUIET),
            ("claude-code", crate::mcp::NOT_SET_UP),
        ] {
            let h = Home::new();
            crate::mcp::write_state(&h, state);
            let w = Windows::new(0, 0, "");
            let mut m = w.server_on(&h, door, "1000", &[]);
            assert_eq!(m.text("due", json!({})).0, says, "{door} {state}");
            std::thread::sleep(Duration::from_millis(300));
            assert!(w.shown().is_empty(), "{door} {state}");
        }
    }
}

#[test]
fn a_config_opens_no_window() {
    let h = Home::new();
    h.init_without_setup();
    let w = Windows::new(0, 0, "");
    let mut m = w.server(&h, "1000");
    assert_eq!(m.text("setup", json!({})).0, crate::mcp::OFFER);
    assert_eq!(m.init["result"]["instructions"], crate::mcp::INSTRUCTIONS);
    std::thread::sleep(Duration::from_millis(300));
    assert!(w.shown().is_empty());
}

#[test]
fn no_window_answers_as_before() {
    let h = Home::new();
    let before = everything(&h);
    let mut m = Mcp::through(&h, "claude-desktop", &[], &[]);
    assert_eq!(m.text("setup", json!({})).0, crate::mcp::OFFER);
    assert_eq!(m.text("due", json!({})).0, crate::mcp::OFFER);
    assert_eq!(everything(&h), before);
}

#[test]
fn setup_already_run_opens_nothing() {
    let h = Home::new();
    h.init();
    let w = Windows::new(0, 0, "");
    let mut m = w.server(&h, "1000");
    assert_eq!(m.text("setup", json!({})).0, crate::mcp::SET_UP);
    assert!(w.shown().is_empty());
}

#[test]
fn nothing_but_the_protocol_is_written_to_stdout() {
    let h = Home::new();
    let w = Windows::new(0, 0, "");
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
    let w = Windows::new(0, 0, "");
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
    assert!(!offer.contains("auto (recommended) or guided"), "{offer}");
    assert!(
        offer.contains("If the person asked to set brain up, call the setup tool now"),
        "{offer}"
    );
    assert!(!offer.contains('`'), "no command on this door: {offer}");
    assert!(w.shown().is_empty(), "only the setup tool opens the window");

    // Claude Code keeps its own choice of auto or guided.
    let h = Home::new();
    let mut m = w.server_on(&h, "claude-code", "1000", &[]);
    assert_eq!(m.init["result"]["instructions"], crate::mcp::INSTRUCTIONS);
    assert_eq!(m.text("due", json!({})).0, crate::mcp::OFFER);
}

#[test]
fn an_extension_without_brain_says_to_open_the_installer() {
    let h = Home::new();
    let w = Windows::new(0, 0, "");
    w.extension_exits(&h);
    w.until_shown(1);
    assert_eq!(w.shown(), [INSTALLER_FIRST]);
    let started = Instant::now();
    while w.opened().is_empty() {
        assert!(started.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(w.opened().trim(), "https://brain.omit.nz/setup");
}

#[test]
fn the_extension_exits_while_its_window_is_open() {
    let h = Home::new();
    let w = Windows::new(0, 0, "*");
    w.extension_exits(&h);
    w.until_shown(1);
    // The extension is gone and the window still up: its yes still opens the page.
    w.release();
    let started = Instant::now();
    while w.opened().is_empty() {
        assert!(started.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(w.opened().trim(), "https://brain.omit.nz/setup");
}

#[test]
fn a_no_opens_nothing() {
    let h = Home::new();
    let before = everything(&h);
    let w = Windows::new(0, 1, "");
    w.extension_exits(&h);
    w.until_shown(1);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(w.shown(), [INSTALLER_FIRST]);
    assert_eq!(w.opened(), "");
    assert_eq!(everything(&h), before, "nothing in brain's own folders");
}

#[test]
fn it_asks_once_however_often_it_is_started() {
    let h = Home::new();
    let w = Windows::new(0, 1, "*");
    w.extension_exits(&h);
    w.until_shown(1);
    // Started again while the window is open: no second window, even with its marker two days
    // old, as the lock alone holds it.
    w.extension_exits(&h);
    set_age(
        &left(&w, "brain-installer-window-asked-"),
        Duration::from_secs(48 * 60 * 60),
    );
    w.extension_exits(&h);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(w.shown().len(), 1);
    w.release();
    // Started again after the answer, once its process has gone: none for a day from the answer,
    // though the window opened two days ago.
    until_free(&w, "brain-installer-window.lock-");
    // The marker was written again on the answer: the test had set it two days back.
    let asked = left(&w, "brain-installer-window-asked-");
    let written = fs::metadata(&asked).unwrap().modified().unwrap();
    assert!(
        written > now() - Duration::from_secs(60 * 60),
        "the marker was not written on the answer"
    );
    for _ in 0..3 {
        w.extension_exits(&h);
    }
    std::thread::sleep(Duration::from_millis(500));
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

#[test]
fn it_asks_again_after_a_day() {
    let h = Home::new();
    let w = Windows::new(0, 1, "");
    w.extension_exits(&h);
    w.until_shown(1);
    let asked = left(&w, "brain-installer-window-asked-");
    // Its process is gone, the marker written on the answer, before the marker is aged and the
    // next start reads it.
    until_free(&w, "brain-installer-window.lock-");
    set_age(&asked, Duration::from_secs(23 * 60 * 60));
    w.extension_exits(&h);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(w.shown().len(), 1, "within the day");
    set_age(&asked, Duration::from_secs(25 * 60 * 60));
    w.extension_exits(&h);
    w.until_shown(2);
}

/// While brain makes its record every other tool answers that it is updating; setup needs none,
/// so it answers as it does on main, on every door.
#[test]
fn setup_answers_while_the_index_is_made() {
    let h = crate::mcp::indexed(&[("a.md", "orchard pruning plan\n")]);
    fs::remove_file(
        h.home
            .path()
            .join("data")
            .join(brain_index::files::BRAIN_MADE),
    )
    .unwrap();
    let w = Windows::new(0, 0, "");
    for door in ["claude-code", "claude-desktop"] {
        let mut m = w.server_on(&h, door, "1000", &[]);
        let (read, _) = m.text("search_my_brain", json!({"query": "orchard"}));
        let (said, failed) = m.text("setup", json!({}));
        assert!(!failed, "{said}");
        assert_ne!(said, read, "{door}");
        assert!(
            said == crate::mcp::SET_UP || said == crate::mcp::OFFER,
            "{door}: {said}"
        );
    }
    assert!(w.shown().is_empty());
}

#[test]
fn a_name_with_a_dash_reaches_setup() {
    let h = Home::new();
    fs::write(
        h.user.path().join(".gitconfig"),
        "[user]\nname = -Test Person\n",
    )
    .unwrap();
    let w = Windows::new(0, 1, "");
    let mut m = w.server(&h, "1000");
    m.text("setup", json!({}));
    let said = outcome(&mut m);
    assert!(said.contains("brain is set up for -Test Person"), "{said}");
    assert_eq!(config(&h).unwrap()["me"].as_str(), Some("-Test Person"));
}

/// What a failed setup said reaches the reply as any tool's failure does: marked a failure, and
/// cut to the same length.
#[test]
fn a_long_failure_is_cut() {
    let h = Home::new();
    let w = Windows::new(1, 0, "");
    let mut m = w.server(&h, "1000");
    m.text("setup", json!({}));
    let started = Instant::now();
    let left = loop {
        if let Some(path) = w.temp("brain-setup-window.outcome-") {
            break path;
        }
        assert!(started.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(50));
    };
    let long = format!("brain setup did not finish: {}", "<x> ".repeat(5_000));
    fs::write(&left, format!("\nfailed\n{long}")).unwrap();
    let (said, failed) = m.text("setup", json!({}));
    assert!(failed, "{said}");
    assert!(said.len() <= 2_000, "{}", said.len());
    assert!(said.starts_with("brain setup did not finish: "), "{said}");
    assert!(!said.contains("<x>"), "cleaned as any failure is: {said}");
}

/// Setup stores its folder resolved and the window keeps the path it showed; one folder either
/// way, so the outcome is still said.
#[test]
fn a_home_behind_a_link_still_hears_the_outcome() {
    let h = Home::new();
    let w = Windows::new(0, 1, "");
    let link = w.dir.path().join("home");
    std::os::unix::fs::symlink(h.user.path(), &link).unwrap();
    let mut m = w.server_on(
        &h,
        "claude-desktop",
        "1000",
        &[
            ("HOME", link.to_str().unwrap()),
            ("BRAIN_TEST_ACCOUNT_HOME", link.to_str().unwrap()),
        ],
    );
    assert!(m.text("setup", json!({})).0.starts_with(OPENED));
    let said = outcome(&mut m);
    assert!(said.contains("brain is set up for Test Person"), "{said}");
    assert!(w.shown()[0].contains(&link.join("brain").display().to_string()));
}

/// The name set up is the one the window showed, whatever the computer says by the time of the
/// yes.
#[test]
fn the_name_shown_is_the_name_set_up() {
    let h = Home::new();
    let w = Windows::new(0, 1, "Set up brain");
    let mut m = w.server(&h, "1000");
    m.text("setup", json!({}));
    w.until_shown(1);
    fs::write(
        h.user.path().join(".gitconfig"),
        "[user]\nname = Someone Else\n",
    )
    .unwrap();
    w.release();
    let said = outcome(&mut m);
    assert!(w.shown()[0].contains("for Test Person,"), "{:?}", w.shown());
    assert!(said.contains("brain is set up for Test Person"), "{said}");
    assert_eq!(config(&h).unwrap()["me"].as_str(), Some("Test Person"));
}

/// A file time in the future is not fresh: a clock set back holds no window up.
#[test]
fn a_clock_set_back_holds_nothing_up() {
    let h = Home::new();
    let w = Windows::new(0, 1, "");
    w.extension_exits(&h);
    w.until_shown(1);
    let asked = left(&w, "brain-installer-window-asked-");
    until_free(&w, "brain-installer-window.lock-");
    set_time(&asked, now() + Duration::from_secs(60 * 60));
    w.extension_exits(&h);
    w.until_shown(2);

    // The setup window's state, written ahead of the clock, is not a window starting.
    let h = Home::new();
    let w = Windows::new(1, 0, "");
    let mut m = w.server(&h, "1000");
    m.text("setup", json!({}));
    assert!(outcome(&mut m).starts_with(NO));
    let tmp = w.dir.path().join("tmp");
    let state = tmp.join(
        left(&w, "brain-setup-window.lock-")
            .file_name()
            .unwrap()
            .to_string_lossy()
            .replace(".lock-", ".state-"),
    );
    fs::write(&state, "starting").unwrap();
    set_time(&state, now() + Duration::from_secs(60 * 60));
    assert!(m.text("setup", json!({})).0.starts_with(OPENED));
    w.until_shown(2);
}

/// An installer window that could not be shown has asked nobody, so the next start tries again;
/// a no keeps it quiet for the day.
#[test]
fn an_installer_window_that_failed_is_asked_again() {
    let h = Home::new();
    let w = Windows::new(0, 2, "");
    w.extension_exits(&h);
    w.until_shown(1);
    let started = Instant::now();
    while w.temp("brain-installer-window-asked-").is_some() {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the marker stayed"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    // The marker goes before the process lets go of the lock.
    until_free(&w, "brain-installer-window.lock-");
    w.extension_exits(&h);
    w.until_shown(2);
}

/// A ~/brain that already has brain's two folders is taken as it is, so the window does not call
/// it new.
#[test]
fn an_existing_notes_folder_is_not_called_new() {
    let h = Home::new();
    let vault = h.user.path().join("brain");
    fs::create_dir_all(vault.join("0-inbox")).unwrap();
    fs::create_dir_all(vault.join("working-memory")).unwrap();
    fs::write(
        vault.join("0-inbox/a.md"),
        "---\nid: 0197b1c2-0000-7000-8000-000000000001\n---\nan invented note\n",
    )
    .unwrap();
    let w = Windows::new(0, 1, "");
    let mut m = w.server(&h, "1000");
    m.text("setup", json!({}));
    let said = outcome(&mut m);
    let shown = &w.shown()[0];
    assert!(shown.contains("with its notes folder at"), "{shown}");
    assert!(!shown.contains("new"), "{shown}");
    assert!(said.contains("brain is set up for Test Person"), "{said}");
}

/// The same folder holding a note brain did not make would be refused by setup, so no window
/// asks for a yes that cannot be kept.
#[test]
fn a_folder_of_their_own_notes_opens_no_window() {
    let h = Home::new();
    let vault = h.user.path().join("brain");
    fs::create_dir_all(vault.join("0-inbox")).unwrap();
    fs::create_dir_all(vault.join("working-memory")).unwrap();
    fs::write(vault.join("0-inbox/mine.md"), "their own words\n").unwrap();
    let w = Windows::new(0, 1, "");
    let mut m = w.server(&h, "1000");
    let before = everything(&h);
    let (said, _) = m.text("setup", json!({}));
    assert_eq!(
        said,
        format!(
            "The folder {} already holds notes brain did not make, so brain cannot set itself up \
             there. No window opened and nothing was written. Say so plainly. If they rename or \
             move that folder, ask again.",
            vault.display()
        )
    );
    std::thread::sleep(Duration::from_millis(300));
    assert!(w.shown().is_empty());
    assert_eq!(everything(&h), before);
}

/// A failure nobody has asked about yet is kept for a day, and said once.
#[test]
fn a_failed_outcome_is_kept_a_day() {
    let h = Home::new();
    let w = Windows::new(1, 0, "");
    let mut m = w.server(&h, "1000");
    m.text("setup", json!({}));
    let left = left(&w, "brain-setup-window.outcome-");
    // Its process is gone before the outcome is made a failure.
    let started = Instant::now();
    while w.temp("brain-setup-window.state-").is_some() {
        assert!(started.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(50));
    }
    fs::write(
        &left,
        "\nfailed\nbrain setup did not finish: an invented reason. Say so plainly.",
    )
    .unwrap();
    set_age(&left, Duration::from_secs(11 * 60));
    let (said, failed) = m.text("setup", json!({}));
    assert!(failed, "{said}");
    assert!(
        said.starts_with("brain setup did not finish: an invented reason."),
        "{said}"
    );
    assert!(m.text("setup", json!({})).0.starts_with(OPENED));
}

/// The window's process group is its own, not the server's, so what ends the server's group
/// leaves the window.
#[test]
fn the_window_has_a_process_group_of_its_own() {
    let h = Home::new();
    let w = Windows::new(1, 0, "*");
    let mut m = w.server(&h, "1000");
    m.text("setup", json!({}));
    w.until_shown(1);
    let window = fs::read_to_string(w.dir.path().join("pgid")).unwrap();
    let out = std::process::Command::new("ps")
        .args(["-o", "pgid=", "-p", &m.pid().to_string()])
        .output()
        .unwrap();
    let server = String::from_utf8(out.stdout).unwrap();
    assert!(!server.trim().is_empty());
    assert_ne!(window.trim(), server.trim());
    w.release();
    outcome(&mut m);
}

/// A no left unread is not said once a config made another way is there: the tool answers as it
/// does with that config.
#[test]
fn an_outcome_a_config_does_not_speak_of_is_dropped() {
    let h = Home::new();
    let w = Windows::new(1, 0, "");
    let mut m = w.server(&h, "1000");
    m.text("setup", json!({}));
    left(&w, "brain-setup-window.outcome-");
    h.init_without_setup();
    assert_eq!(m.text("setup", json!({})).0, crate::mcp::OFFER);
}

/// The window process itself looks for a config first: over one it shows nothing.
#[test]
fn a_window_process_over_a_config_shows_nothing() {
    let h = Home::new();
    h.init_without_setup();
    let w = Windows::new(0, 0, "");
    let out = h
        .command()
        .arg("setup-window")
        .envs(w.env(&h, "1000"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(w.shown().is_empty());
}

/// `from` copied whole to `to`.
fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let there = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &there);
        } else {
            fs::copy(entry.path(), &there).unwrap();
        }
    }
}

/// A brain set up once, with its config gone: its record stays in the store.
fn on_record_without_config(h: &Home, vault: &Path) {
    h.init_at(vault);
    fs::remove_file(h.home.path().join("config/config.toml")).unwrap();
}

/// ~/brain a copy of a folder on record, its mark and all, while the recorded folder is itself a
/// copy put back, as a restore leaves it: only the person can say which is theirs. The server
/// neither asks it on the protocol nor opens a window, and goes on answering.
#[test]
fn a_folder_in_doubt_is_refused_and_never_asked() {
    let h = Home::new();
    on_record_without_config(&h, h.vault.path());
    let copy = h.user.path().join("brain");
    copy_tree(h.vault.path(), &copy);
    let away = h.user.path().join("away");
    fs::rename(h.vault.path(), &away).unwrap();
    copy_tree(&away, h.vault.path());
    let w = Windows::new(0, 1, "");
    let mut m = w.server(&h, "1000");
    let before = everything(&h);
    let refusal = format!(
        "The folder {} already holds notes brain did not make, so brain cannot set itself up \
         there. No window opened and nothing was written. Say so plainly. If they rename or move \
         that folder, ask again.",
        copy.display()
    );
    assert_eq!(m.text("setup", json!({})).0, refusal);
    assert_eq!(m.text("setup", json!({})).0, refusal);
    std::thread::sleep(Duration::from_millis(300));
    assert!(w.shown().is_empty());
    assert_eq!(everything(&h), before);
}

/// ~/brain the folder on record itself is brain's, whatever note was written into it by hand.
#[test]
fn the_folder_on_record_opens_the_window() {
    let h = Home::new();
    let vault = h.user.path().join("brain");
    on_record_without_config(&h, &vault);
    fs::write(vault.join("0-inbox/mine.md"), "their own words\n").unwrap();
    let w = Windows::new(1, 0, "");
    let mut m = w.server(&h, "1000");
    assert!(m.text("setup", json!({})).0.starts_with(OPENED));
    assert!(outcome(&mut m).starts_with(NO));
    assert_eq!(w.shown().len(), 1);
}

/// A store that is behind is not brought up to date to look at it: its bytes stay as they are
/// until a yes, and the window opens.
#[test]
fn a_store_behind_keeps_its_bytes_until_the_yes() {
    use brain_index::db::{self, Durability};
    use brain_index::files;
    use brain_index::store::MIGRATIONS;
    let h = Home::new();
    let store = h.home.path().join("data").join(files::BRAIN);
    fs::create_dir_all(store.parent().unwrap()).unwrap();
    drop(db::open(&store, &MIGRATIONS.first(2), Durability::Full).unwrap());
    fs::write(store.with_file_name(files::BRAIN_MADE), "").unwrap();
    // A ~/brain to look up, so the store is opened.
    fs::create_dir_all(h.user.path().join("brain/0-inbox")).unwrap();
    fs::create_dir_all(h.user.path().join("brain/working-memory")).unwrap();
    let before = fs::read(&store).unwrap();
    let w = Windows::new(1, 0, "");
    let mut m = w.server(&h, "1000");
    assert!(m.text("setup", json!({})).0.starts_with(OPENED));
    assert!(outcome(&mut m).starts_with(NO));
    assert_eq!(fs::read(&store).unwrap(), before);
}

/// With a config, a failure is kept no longer than any other outcome: one that failed before
/// they set brain up another way is not said hours later.
#[test]
fn a_failed_outcome_goes_with_a_config_after_ten_minutes() {
    let h = Home::new();
    let w = Windows::new(1, 0, "");
    let mut m = w.server(&h, "1000");
    m.text("setup", json!({}));
    let left = left(&w, "brain-setup-window.outcome-");
    let started = Instant::now();
    while w.temp("brain-setup-window.state-").is_some() {
        assert!(started.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(50));
    }
    h.init_without_setup();
    fs::write(
        &left,
        format!(
            "{}\nfailed\nbrain setup did not finish: an invented reason. Say so plainly.",
            h.vault.path().display()
        ),
    )
    .unwrap();
    set_age(&left, Duration::from_secs(11 * 60));
    assert_eq!(m.text("setup", json!({})).0, crate::mcp::OFFER);
}

/// A store that opens and then cannot answer, its vaults table gone, refuses nothing: setup
/// itself says what is wrong with it, after the yes.
#[test]
fn a_store_that_cannot_answer_opens_the_window() {
    let h = Home::new();
    on_record_without_config(&h, h.vault.path());
    let store = h.home.path().join("data").join(brain_index::files::BRAIN);
    rusqlite::Connection::open(&store)
        .unwrap()
        .execute_batch("PRAGMA foreign_keys = OFF; DROP TABLE vaults")
        .unwrap();
    fs::create_dir_all(h.user.path().join("brain/0-inbox")).unwrap();
    fs::create_dir_all(h.user.path().join("brain/working-memory")).unwrap();
    let w = Windows::new(1, 0, "");
    let mut m = w.server(&h, "1000");
    assert!(m.text("setup", json!({})).0.starts_with(OPENED));
    assert!(outcome(&mut m).starts_with(NO));
    assert_eq!(w.shown().len(), 1);
}
