//! The helpers a session starts, `brain mcp` and `brain listen`, end when the session's process is
//! gone, even with their input still open: an AI app that quits or is killed does not always close
//! it, and a Mac collected dozens of helpers that way, a day or two old.

use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::{Duration, Instant};

use super::Home;

/// A helper looks at its parent every 2 s, so a working one ends about 2 s after its parent and a
/// broken one never does. 20 s is ten looks: a loaded runner has that much slack, and a run that
/// takes it is still far short of the hours a leaked helper lives.
const BOUND: Duration = Duration::from_secs(20);

/// Long enough for a helper to be past its start and in the wait it never leaves.
const SETTLED: Duration = Duration::from_millis(1500);

/// `command` started by an intermediate parent (`sh` on Unix, `cmd` on Windows), whose own input
/// it shares. The test holds that input open, so only its parent going can end the helper.
pub(crate) struct Orphan {
    parent: Child,
    pid: u32,
    /// Held until the end, so the helper never reads the end of its input.
    _input: ChildStdin,
}

impl Orphan {
    pub(crate) fn start(command: &Command) -> Orphan {
        let mut parent = shell(command);
        for (key, value) in command.get_envs() {
            match value {
                Some(v) => parent.env(key, v),
                None => parent.env_remove(key),
            };
        }
        if let Some(dir) = command.get_current_dir() {
            parent.current_dir(dir);
        }
        let mut parent = parent
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let input = parent.stdin.take().unwrap();
        let pid = child_of(&mut parent);
        Orphan {
            parent,
            pid,
            _input: input,
        }
    }

    pub(crate) fn alive(&self) -> bool {
        alive(self.pid)
    }

    /// Kills the parent alone, as a session that ends leaves its helpers.
    pub(crate) fn lose_parent(&mut self) {
        self.parent.kill().unwrap();
        self.parent.wait().unwrap();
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
    /// Ends a helper the old code leaves running, so the test does not.
    fn drop(&mut self) {
        let _ = self.parent.kill();
        let _ = self.parent.wait();
        if self.alive() {
            kill(self.pid);
        }
    }
}

/// A shell that starts `command` in the background on its own input, says the child's id, and
/// waits for it.
#[cfg(unix)]
fn shell(command: &Command) -> Command {
    let mut sh = Command::new("sh");
    // A background job's input is /dev/null unless it is named, so the shell's own is passed on.
    sh.arg("-c")
        .arg(r#"exec 3<&0; "$@" <&3 3<&- >/dev/null 2>&1 & echo $!; exec 3<&-; wait"#)
        .arg("sh")
        .arg(command.get_program())
        .args(command.get_args());
    sh
}

#[cfg(unix)]
fn child_of(parent: &mut Child) -> u32 {
    use std::io::{BufRead, BufReader};
    let mut pid = String::new();
    BufReader::new(parent.stdout.take().unwrap())
        .read_line(&mut pid)
        .unwrap();
    pid.trim().parse().unwrap()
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
    let _ = Command::new("kill").arg(pid.to_string()).status();
}

/// `cmd` runs `command` as its child, which inherits its input.
#[cfg(windows)]
fn shell(command: &Command) -> Command {
    let mut cmd = Command::new("cmd");
    cmd.args(["/d", "/c"])
        .arg(command.get_program())
        .args(command.get_args());
    cmd
}

/// Windows has no `$!`, so the child is found by its parent's id.
#[cfg(windows)]
fn child_of(parent: &mut Child) -> u32 {
    let query = format!(
        "(Get-CimInstance Win32_Process -Filter \"ParentProcessId={} and Name='brain.exe'\").ProcessId",
        parent.id()
    );
    let end = Instant::now() + BOUND;
    loop {
        let out = powershell(&query);
        if let Ok(pid) = out.trim().parse() {
            return pid;
        }
        assert!(Instant::now() < end, "cmd started no brain: {out:?}");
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

/// Before setup, with no session, a listener only waits for its reader, and still ends.
#[test]
fn an_idle_listener_ends_when_its_parent_is_gone() {
    let h = Home::new();
    let mut listen = h.command();
    listen.arg("listen");
    Orphan::start(&listen).ends_with_its_parent("an idle brain listen", BOUND);
}
