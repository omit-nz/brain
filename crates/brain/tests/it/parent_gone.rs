//! The helpers a session starts, `brain mcp` and `brain listen`, end when the session's process is
//! gone, even with their input still open: an AI app that quits or is killed does not always close
//! it, and a Mac collected dozens of helpers that way, a day or two old.

use std::fs;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::json;

use super::Home;
use super::calls::{db, one_note, written};
use super::mcp::{Mcp, indexed};

/// A helper looks at its parent every 2 s, so a working one ends about 2 s after its parent and a
/// broken one never does. 20 s is ten looks: a loaded runner has that much slack, and a run that
/// takes it is still far short of the hours a leaked helper lives.
const BOUND: Duration = Duration::from_secs(20);

/// Long enough for a helper to be past its start and in the wait it never leaves.
const SETTLED: Duration = Duration::from_millis(1500);

/// A helper started by an intermediate parent (`sh` on Unix, `cmd` on Windows), whose input it
/// shares. The test holds that input open, so only its parent going can end the helper.
pub(crate) struct Orphan {
    /// The process the test kills: the helper's parent, or its grandparent when a shell sits
    /// between them as the plugin's monitor puts one.
    top: u32,
    /// `top` as the test started it, to reap, unless an `Mcp` speaking to the helper holds it.
    reaped: Option<Child>,
    /// The shell between `top` and the helper, which outlives `top`.
    wrapper: Option<u32>,
    pid: u32,
    /// Held until the end, so the helper never reads the end of its input.
    _input: Option<ChildStdin>,
}

/// How the helper is started.
#[derive(Clone, Copy, PartialEq)]
enum Shape {
    /// Under a shell, its output thrown away.
    Parent,
    /// Under a shell that an app started, as the plugin runs `brain listen`: the app is killed.
    Shell,
    /// Under a shell, its output the test's to read.
    Speaking,
}

impl Orphan {
    pub(crate) fn start(command: &Command) -> Orphan {
        Orphan::held(command, Shape::Parent)
    }

    /// `start`, with a shell between the helper and the process the test kills.
    pub(crate) fn through_a_shell(command: &Command) -> Orphan {
        Orphan::held(command, Shape::Shell)
    }

    fn held(command: &Command, shape: Shape) -> Orphan {
        let (mut orphan, top, input, _) = Orphan::spawn(command, shape, Stdio::null());
        orphan.reaped = Some(top);
        orphan._input = Some(input);
        orphan
    }

    /// A server spoken to by the test through its parent, as an AI app runs `brain mcp`.
    fn speaking(command: &Command, err: &Path, modelled: Option<PathBuf>) -> (Orphan, Mcp) {
        let err = fs::File::create(err).unwrap().into();
        let (orphan, top, input, output) = Orphan::spawn(command, Shape::Speaking, err);
        (orphan, Mcp::attach(top, input, output, modelled))
    }

    fn spawn(
        command: &Command,
        shape: Shape,
        err: Stdio,
    ) -> (Orphan, Child, ChildStdin, BufReader<ChildStdout>) {
        let mut parent = shell(command, shape);
        for (key, value) in command.get_envs() {
            match value {
                Some(v) => parent.env(key, v),
                None => parent.env_remove(key),
            };
        }
        if let Some(dir) = command.get_current_dir() {
            parent.current_dir(dir);
        }
        let mut top = parent
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(err)
            .spawn()
            .unwrap();
        let input = top.stdin.take().unwrap();
        let mut output = BufReader::new(top.stdout.take().unwrap());
        let (wrapper, pid) = started(&top, &mut output, shape);
        let orphan = Orphan {
            top: top.id(),
            reaped: None,
            wrapper,
            pid,
            _input: None,
        };
        (orphan, top, input, output)
    }

    pub(crate) fn alive(&self) -> bool {
        alive(self.pid)
    }

    /// Kills the top process alone, as a session that ends leaves its helpers.
    pub(crate) fn lose_parent(&mut self) {
        match self.reaped.as_mut() {
            Some(top) => {
                top.kill().unwrap();
                top.wait().unwrap();
            }
            None => kill(self.top),
        }
        if let Some(wrapper) = self.wrapper {
            assert!(alive(wrapper), "the shell went with the app");
        }
    }

    /// Whether the helper ended within `bound`.
    pub(crate) fn ends_within(&self, bound: Duration) -> bool {
        let end = Instant::now() + bound;
        while self.alive() {
            if Instant::now() >= end {
                return false;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        true
    }

    /// Asserts the helper outlives nothing but its parent: alive past its start, gone within
    /// `bound` of its parent.
    pub(crate) fn ends_with_its_parent(mut self, what: &str, bound: Duration) {
        std::thread::sleep(SETTLED);
        assert!(self.alive(), "{what} ended with its parent still there");
        self.lose_parent();
        assert!(self.ends_within(bound), "{what} outlived its parent");
    }
}

impl Drop for Orphan {
    /// Ends a helper the old code leaves running, and its shell, so the test does not.
    fn drop(&mut self) {
        if let Some(top) = self.reaped.as_mut() {
            let _ = top.kill();
            let _ = top.wait();
        }
        for pid in self.wrapper.into_iter().chain([self.pid]) {
            if alive(pid) {
                kill(pid);
            }
        }
    }
}

/// A shell that starts `command` in the background on its own input, says the ids it started,
/// and waits. A background job's input is /dev/null unless it is named, so it is passed on by
/// hand. With `Shape::Shell` a second shell sits between, waiting on the helper as the monitor's
/// `sh -c` does.
#[cfg(unix)]
fn shell(command: &Command, shape: Shape) -> Command {
    let script = match shape {
        Shape::Parent => {
            r#"exec 3<&0; "$@" <&3 3<&- >/dev/null 2>&1 & echo helper $!; exec 3<&-; wait"#
        }
        Shape::Speaking => r#"exec 3<&0; "$@" <&3 3<&- & echo helper $!; exec 3<&-; wait"#,
        Shape::Shell => concat!(
            r#"exec 3<&0; sh -c 'echo shell $$; exec 4<&0; "$@" <&4 4<&- >/dev/null 2>&1 & "#,
            r#"echo helper $!; exec 4<&-; wait' sh "$@" <&3 3<&- & exec 3<&-; wait"#
        ),
    };
    let mut sh = Command::new("sh");
    sh.arg("-c")
        .arg(script)
        .arg("sh")
        .arg(command.get_program())
        .args(command.get_args());
    sh
}

/// The shell between, if any, and the helper, as the shells said them.
#[cfg(unix)]
fn started(_: &Child, output: &mut BufReader<ChildStdout>, shape: Shape) -> (Option<u32>, u32) {
    use std::io::BufRead;
    let (mut wrapper, mut helper) = (None, None);
    while helper.is_none() || (shape == Shape::Shell && wrapper.is_none()) {
        let mut line = String::new();
        assert!(
            output.read_line(&mut line).unwrap() > 0,
            "the shell named no helper"
        );
        match line.trim().split_once(' ') {
            Some(("shell", pid)) => wrapper = Some(pid.parse().unwrap()),
            Some(("helper", pid)) => helper = Some(pid.parse().unwrap()),
            _ => panic!("the shell said {line:?}"),
        }
    }
    (wrapper, helper.unwrap())
}

#[cfg(unix)]
fn alive(pid: u32) -> bool {
    Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(Stdio::null())
        .status()
        .unwrap()
        .success()
}

#[cfg(unix)]
fn kill(pid: u32) {
    let _ = Command::new("kill").args(["-9", &pid.to_string()]).status();
}

/// `cmd` runs `command` as its child, which inherits its input and output. With `Shape::Shell` a
/// second `cmd` sits between, waiting on the helper.
#[cfg(windows)]
fn shell(command: &Command, shape: Shape) -> Command {
    let mut cmd = Command::new("cmd");
    cmd.args(["/d", "/c"]);
    if shape == Shape::Shell {
        cmd.args(["cmd", "/d", "/c"]);
    }
    cmd.arg(command.get_program()).args(command.get_args());
    cmd
}

/// Windows has no `$!`, so each child is found by its parent's id.
#[cfg(windows)]
fn started(top: &Child, _: &mut BufReader<ChildStdout>, shape: Shape) -> (Option<u32>, u32) {
    let wrapper = (shape == Shape::Shell).then(|| child_of(top.id(), "cmd.exe"));
    let helper = child_of(wrapper.unwrap_or(top.id()), "brain.exe");
    (wrapper, helper)
}

#[cfg(windows)]
fn child_of(parent: u32, name: &str) -> u32 {
    let query = format!(
        "(Get-CimInstance Win32_Process -Filter \"ParentProcessId={parent} and Name='{name}'\").ProcessId"
    );
    let end = Instant::now() + BOUND;
    loop {
        let out = powershell(&query);
        if let Ok(pid) = out.trim().parse() {
            return pid;
        }
        assert!(Instant::now() < end, "{parent} started no {name}: {out:?}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(windows)]
fn alive(pid: u32) -> bool {
    powershell(&format!(
        "[bool](Get-Process -Id {pid} -ErrorAction SilentlyContinue)"
    ))
    .trim()
        == "True"
}

#[cfg(windows)]
fn kill(pid: u32) {
    let _ = Command::new("taskkill")
        .args(["/F", "/PID", &pid.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(windows)]
fn powershell(script: &str) -> String {
    let out = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn an_mcp_server_ends_when_its_parent_is_gone() {
    let h = Home::new();
    h.init();
    let mut mcp = h.command();
    mcp.args(["mcp", "--door", "claude-code"]);
    Orphan::start(&mcp).ends_with_its_parent("brain mcp", BOUND);
}

#[test]
fn a_listener_ends_when_its_parent_is_gone() {
    let h = Home::new();
    h.init();
    let mut listen = h.command();
    listen.arg("listen").env("CLAUDE_CODE_SESSION_ID", "s1");
    Orphan::start(&listen).ends_with_its_parent("brain listen", BOUND);
}

/// The plugin's monitor runs `brain listen` through a shell, which waits on it and outlives the
/// app: the listener ends with the app all the same.
#[test]
fn a_listener_started_through_a_shell_ends_when_the_app_is_gone() {
    let h = Home::new();
    h.init();
    let mut listen = h.command();
    listen.arg("listen").env("CLAUDE_CODE_SESSION_ID", "s1");
    Orphan::through_a_shell(&listen).ends_with_its_parent("brain listen under a shell", BOUND);
}

/// Before setup, with no session, a listener only waits for its reader, and still ends.
#[test]
fn an_idle_listener_ends_when_its_parent_is_gone() {
    let h = Home::new();
    let mut listen = h.command();
    listen.arg("listen");
    Orphan::start(&listen).ends_with_its_parent("an idle brain listen", BOUND);
}

/// The record of a call still queued for a busy store is written before a server whose client
/// has gone exits, as it is at the end of its input.
#[test]
fn a_server_whose_parent_goes_still_writes_its_last_call_record() {
    let h = one_note();
    let (command, err, modelled) =
        Mcp::command(&crate::built(), &h, "claude-code", &[], &[], "mcp.err");
    let (mut orphan, mut m) = Orphan::speaking(&command, &err, modelled);
    m.text("room_list", json!({}));
    written(&h, 1);
    let held = db(&h);
    held.execute_batch("BEGIN IMMEDIATE").unwrap();
    m.text("due", json!({"within_days": 7}));
    // The record waits up to 5 s for the store, and the reply comes 1 s into that wait
    // (`calls::WAIT`), so the record gives up about 4 s after the reply. The server sees its parent
    // gone within about 2 s of it. The store is let go 2.5 s after the reply: after a server that
    // wrote no record on its way out would have gone, and 1.5 s before the record gives up.
    let called = Instant::now();
    orphan.lose_parent();
    std::thread::sleep(Duration::from_millis(2500).saturating_sub(called.elapsed()));
    held.execute_batch("COMMIT").unwrap();
    assert!(orphan.ends_within(BOUND), "brain mcp outlived its parent");
    let listed = written(&h, 2);
    assert!(
        listed.iter().any(|c| c["args"]["within_days"] == 7),
        "{listed:?}"
    );
}

/// A save that has written its note and is taking back the gaps it answers when the client goes
/// is finished before the server exits, so no gap the note answers is left open.
#[test]
fn a_save_in_flight_when_the_parent_goes_is_finished() {
    let h = indexed(&[]);
    let ort = std::env::var("ORT_DYLIB_PATH")
        .expect("set ORT_DYLIB_PATH (scripts/fetch-ort.sh); CI does");
    // Longer than the server takes to see its parent gone.
    let env = [
        ("ORT_DYLIB_PATH", ort.as_str()),
        ("BRAIN_TEST_JUDGING_PAUSE_MS", "6000"),
    ];
    let (command, err, modelled) =
        Mcp::command(&crate::built(), &h, "claude-code", &env, &[], "mcp.err");
    let (mut orphan, mut m) = Orphan::speaking(&command, &err, modelled);
    let van = "which day does the van go to the garage";
    let (said, _) = m.text("search_my_brain", json!({"query": van}));
    assert!(said.contains("logged as a gap"), "{said}");
    m.send_call(
        "capture",
        json!({"text": "The van goes to the garage on Friday."}),
    );
    // Into the pause, with the note written and its gap still held. A fixed sleep can end before
    // a loaded runner has begun the save, which a closing server then rightly never begins.
    noted(&h);
    orphan.lose_parent();
    assert!(orphan.ends_within(BOUND), "brain mcp outlived its parent");
    let gaps = h.run(&["gaps", "--json"]);
    assert!(!gaps.contains("garage"), "{gaps}");
}

/// Waits for the first save's note, which a save writes before it judges the gaps.
fn noted(h: &Home) {
    let end = Instant::now() + BOUND;
    while h.inbox().is_empty() {
        assert!(Instant::now() < end, "the save wrote no note");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A server spoken to through its parent, whose saves pause for `pause_ms` after their note.
fn pausing(h: &Home, pause_ms: &str) -> (Orphan, Mcp, PathBuf) {
    let env = [("BRAIN_TEST_JUDGING_PAUSE_MS", pause_ms)];
    let (command, err, modelled) =
        Mcp::command(&crate::built(), h, "claude-code", &env, &[], "mcp.err");
    let (orphan, m) = Orphan::speaking(&command, &err, modelled);
    (orphan, m, err)
}

/// A call that reaches a server once it has seen its parent gone is never begun, so the exit
/// that follows the running save cannot cut it.
#[test]
fn a_call_arriving_after_the_parent_is_gone_is_not_begun() {
    let h = indexed(&[]);
    let (mut orphan, mut m, err) = pausing(&h, "6000");
    m.send_call(
        "capture",
        json!({"text": "The van goes to the garage on Friday."}),
    );
    noted(&h);
    orphan.lose_parent();
    // Sent once the server says it is closing, not after a fixed time a loaded runner can
    // outlast; the running save still has seconds of its pause left.
    let end = Instant::now() + BOUND;
    while !fs::read_to_string(&err)
        .unwrap_or_default()
        .contains("has gone; finishing the calls running")
    {
        assert!(Instant::now() < end, "the server never said it was closing");
        std::thread::sleep(Duration::from_millis(20));
    }
    m.send_call_if_open("capture", json!({"text": "Quotes hold for 30 days."}));
    assert!(orphan.ends_within(BOUND), "brain mcp outlived its parent");
    assert_eq!(h.inbox().len(), 1, "{:?}", h.inbox());
}

/// A call that never ends holds a server whose parent has gone for at most its bound.
#[test]
fn a_call_that_never_ends_does_not_hold_a_server_past_its_bound() {
    let h = indexed(&[]);
    let (mut orphan, mut m, _) = pausing(&h, "60000");
    m.send_call(
        "capture",
        json!({"text": "The van goes to the garage on Friday."}),
    );
    noted(&h);
    orphan.lose_parent();
    // The server sees its parent gone within about 2 s and waits 30 s for the calls running, so
    // it ends about 32 s on; held by the call it would end with the 60 s pause. 46 s is halfway.
    assert!(
        orphan.ends_within(Duration::from_secs(46)),
        "a call held the server past its bound"
    );
}
