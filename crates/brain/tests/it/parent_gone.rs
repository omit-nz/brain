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
#[cfg(unix)]
use super::calls::db;
use super::calls::{one_note, written};
use super::mcp::installed_brain;
use super::mcp::{Mcp, indexed};
#[cfg(unix)]
use super::mcp::{alive as stand_in_alive, install_stand_in, read};

/// Every wait here is for a thing that happens, or for the helper to end without it. This is where
/// a wait gives up on a helper that hangs, which is what a broken one does: no working one is
/// meant to come near it, on a slow computer either, and nothing is told apart by it. Short of the
/// 120 s at which the runner ends a test, so the test says what hung, and ends it.
pub(crate) const STUCK: Duration = Duration::from_secs(90);

/// Set for a server so that it runs into none of its own bounds as it ends, in a test that is not
/// about them: an hour, longer than any test.
const UNBOUNDED: (&str, &str) = ("BRAIN_TEST_LAST_WAITS_MS", "3600000");

/// What a helper says in its steps each time it looks and finds its parent there.
const LOOKED: &str = "parent there";

/// Waits for `done`, or gives up as `what` once `STUCK` has passed.
fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + STUCK;
    while !done() {
        assert!(Instant::now() < end, "still waiting: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A place a server waits at until the test lets it go on (`brain_platform::fs::wait_at_gate`).
struct Gate(PathBuf);

impl Gate {
    /// A gate that holds nothing until it is shut.
    fn open(h: &Home, name: &str) -> Gate {
        Gate(h.home.path().join(name))
    }

    /// A gate that holds the first to come to it.
    fn shut(h: &Home, name: &str) -> Gate {
        let gate = Gate::open(h, name);
        gate.shut_now();
        gate
    }

    fn shut_now(&self) {
        fs::write(&self.0, "").unwrap();
    }

    fn path(&self) -> &str {
        self.0.to_str().unwrap()
    }

    /// Waits for `orphan`'s helper to be held here. False when it ended and never was.
    fn holds(&self, orphan: &Orphan) -> bool {
        orphan.comes_to("a gate", || self.0.with_extension("waiting").exists())
    }

    fn let_go(&self) {
        fs::remove_file(self.0.with_extension("waiting")).unwrap();
    }
}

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
    /// The folder of the file the helper says its steps in (`brain_platform::fs::test_step`).
    steps: tempfile::TempDir,
}

/// How the helper is started.
#[derive(Clone, Copy, PartialEq)]
enum Shape {
    /// Under a shell, its output thrown away.
    Parent,
    /// Under a shell that an app started, as the plugin runs `brain listen`: the app is killed.
    #[cfg(unix)]
    Shell,
    /// Under a shell, an app, whose own parent has gone before the helper starts.
    Launched,
    /// Under a shell that exits before the helper first looks at it, the test still holding it.
    #[cfg(unix)]
    Orphaned,
    /// Under a shell, its output the test's to read.
    Speaking,
}

impl Orphan {
    pub(crate) fn start(command: &Command) -> Orphan {
        Orphan::held(command, Shape::Parent)
    }

    /// `start`, with a shell between the helper and the process the test kills.
    #[cfg(unix)]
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
        Orphan::speaking_to(command, fs::File::create(err).unwrap().into(), modelled)
    }

    /// `speaking`, its stderr `err`.
    fn speaking_to(command: &Command, err: Stdio, modelled: Option<PathBuf>) -> (Orphan, Mcp) {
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
        let steps = tempfile::tempdir().unwrap();
        let mut top = parent
            .env("BRAIN_TEST_STEPS", steps.path().join("steps"))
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
            steps,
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
            // The helper can see its app gone and end, and its shell with it, before this looks.
            // The shell is looked at first: one gone while the helper is still there went with
            // the app.
            let shell_there = alive(wrapper);
            assert!(shell_there || !self.alive(), "the shell went with the app");
        }
    }

    /// Whether the helper ended, waited for until it hangs.
    pub(crate) fn ends(&self) -> bool {
        let end = Instant::now() + STUCK;
        while self.alive() {
            if Instant::now() >= end {
                return false;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        true
    }

    /// How often the process `pid` said `step`.
    fn said_by(&self, pid: u32, step: &str) -> usize {
        let line = format!("{pid} {step}");
        fs::read_to_string(self.steps.path().join("steps"))
            .unwrap_or_default()
            .lines()
            .filter(|l| *l == line)
            .count()
    }

    /// How often the helper said `step`.
    fn said(&self, step: &str) -> usize {
        self.said_by(self.pid, step)
    }

    /// Waits for `done`, which the helper brings about. False when it ended and had not.
    fn comes_to(&self, what: &str, done: impl Fn() -> bool) -> bool {
        let mut came = false;
        wait_for(what, || {
            // Asked in this order, so what it did just before it ended counts.
            let ended = !self.alive();
            came = done();
            came || ended
        });
        came
    }

    /// Waits for the helper to have said `step` at least `times`. False when it ended first.
    fn says(&self, step: &str, times: usize) -> bool {
        self.comes_to(step, || self.said(step) >= times)
    }

    /// Waits for the server, which writes to `err`, to say on it that it is closing.
    fn closes(&self, err: &Path) {
        let closing = || {
            fs::read_to_string(err)
                .unwrap_or_default()
                .contains("has gone; no new call starts")
        };
        assert!(
            self.comes_to("the server to say it is closing", closing),
            "the server never said it was closing"
        );
    }

    /// Asserts the helper outlives nothing but its parent: there after it has looked at its parent
    /// and gone on, and gone once its parent is.
    pub(crate) fn ends_with_its_parent(mut self, what: &str) {
        assert!(
            self.says(LOOKED, 2) && self.alive(),
            "{what} ended with its parent still there"
        );
        self.lose_parent();
        assert!(self.ends(), "{what} outlived its parent");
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
/// `sh -c` does. With `Shape::Launched` the first shell exits at once, and the second, given its
/// id, starts the helper once it is no longer that shell's child. With `Shape::Orphaned` the
/// second shell becomes the helper once it is no longer the first shell's child.
#[cfg(unix)]
fn shell(command: &Command, shape: Shape) -> Command {
    let script = match shape {
        Shape::Orphaned => concat!(
            r#"exec 3<&0; sh -c 't=$1; shift; while [ "$(ps -o ppid= -p $$ | tr -d " ")" = "$t" ]; "#,
            r#"do sleep 0.05; done; exec "$@"' sh "$$" "$@" <&3 3<&- >/dev/null 2>&1 & "#,
            r#"echo helper $!; exec 3<&-"#
        ),
        Shape::Launched => concat!(
            r#"exec 3<&0; sh -c 't=$1; shift; while [ "$(ps -o ppid= -p $$ | tr -d " ")" = "$t" ]; "#,
            r#"do sleep 0.05; done; echo shell $$; exec 4<&0; "$@" <&4 4<&- >/dev/null 2>&1 & "#,
            r#"echo helper $!; exec 4<&-; wait' sh "$$" "$@" <&3 3<&- & exec 3<&-"#
        ),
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
    let between = matches!(shape, Shape::Shell | Shape::Launched);
    while helper.is_none() || (between && wrapper.is_none()) {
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

/// `cmd` runs `command` as its child, which inherits its input. Its output is the test's to read
/// only with `Shape::Speaking`, and thrown away otherwise. With `Shape::Launched` the first `cmd`
/// starts a second one, which runs the helper, and exits at once. The line is quoted by hand, for
/// `cmd /s /c` keeps it as given: each word in quotes, so a space is kept. Where a line is quoted
/// again, as `Shape::Launched` quotes it, the first `cmd` sees the words outside quotes, so every
/// character `cmd` acts on outside them is refused, as are `%` and `"`, which it acts on inside
/// them too.
#[cfg(windows)]
fn shell(command: &Command, shape: Shape) -> Command {
    use std::os::windows::process::CommandExt;
    let line = std::iter::once(command.get_program())
        .chain(command.get_args())
        .map(|word| {
            let word = word.to_str().expect("a word cmd can be given");
            let acted_on = ['%', '"', '&', '^', '(', ')', '<', '>', '|'];
            assert!(!word.contains(acted_on), "cmd cannot be given {word:?}");
            format!("\"{word}\"")
        })
        .collect::<Vec<_>>()
        .join(" ");
    let body = match shape {
        Shape::Speaking => line,
        Shape::Parent => format!("{line} >NUL 2>&1"),
        Shape::Launched => format!("start \"\" /b cmd /d /s /c \"{line} >NUL 2>&1\""),
    };
    let mut cmd = Command::new("cmd");
    cmd.raw_arg(format!("/d /s /c \"{body}\""));
    cmd
}

/// Windows has no `$!`, so each child is found by its parent's id, which Windows keeps after the
/// parent has gone.
#[cfg(windows)]
fn started(top: &Child, _: &mut BufReader<ChildStdout>, shape: Shape) -> (Option<u32>, u32) {
    let wrapper = (shape == Shape::Launched).then(|| child_of(top.id(), "cmd.exe"));
    let helper = child_of(wrapper.unwrap_or(top.id()), "brain.exe");
    (wrapper, helper)
}

#[cfg(windows)]
fn child_of(parent: u32, name: &str) -> u32 {
    let query = format!(
        "(Get-CimInstance Win32_Process -Filter \"ParentProcessId={parent} and Name='{name}'\").ProcessId"
    );
    let end = Instant::now() + STUCK;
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
    Orphan::start(&mcp).ends_with_its_parent("brain mcp");
}

#[test]
fn a_listener_ends_when_its_parent_is_gone() {
    let h = Home::new();
    h.init();
    let mut listen = h.command();
    listen.arg("listen").env("CLAUDE_CODE_SESSION_ID", "s1");
    Orphan::start(&listen).ends_with_its_parent("brain listen");
}

/// The plugin's monitor runs `brain listen` through a shell, which waits on it and outlives the
/// app: the listener ends with the app all the same. Not on Windows, which watches the parent
/// alone.
#[cfg(unix)]
#[test]
fn a_listener_started_through_a_shell_ends_when_the_app_is_gone() {
    let h = Home::new();
    h.init();
    let mut listen = h.command();
    listen.arg("listen").env("CLAUDE_CODE_SESSION_ID", "s1");
    Orphan::through_a_shell(&listen).ends_with_its_parent("brain listen under a shell");
}

/// An app's own parent can be gone before the app starts a listener, a launcher that has done its
/// work. Windows keeps the ids of processes that have ended, and once took that for the app going,
/// so the listener ended as it began: it listens until the app goes.
#[test]
fn a_listener_whose_apps_launcher_has_gone_listens_until_the_app_goes() {
    let h = Home::new();
    h.init();
    let mut listen = h.command();
    listen.arg("listen").env("CLAUDE_CODE_SESSION_ID", "s1");
    let orphan = Orphan::held(&listen, Shape::Launched);
    assert!(
        orphan.says(LOOKED, 2) && orphan.alive(),
        "brain listen ended with its app still there"
    );
    kill(orphan.wrapper.expect("the app"));
    assert!(orphan.ends(), "brain listen outlived its app");
}

/// A helper whose parent ended before the helper first looked at it, while the process that
/// started that parent still holds it: Windows still opens a process that has ended while it is
/// held, and took that for a parent that had just gone, so the helper ended as it began. Unix has
/// handed the helper on by then. Its parent being gone already, it is never said gone. Unix only:
/// the shape waits there until the helper's parent has changed, and on Windows nothing can make
/// the helper look only once cmd has ended, so the unit test
/// `an_ended_parent_still_held_is_not_watched` in brain-platform pins it there.
#[cfg(unix)]
#[test]
fn a_helper_whose_parent_had_gone_before_it_looked_keeps_running() {
    let h = Home::new();
    h.init();
    let mut listen = h.command();
    listen.arg("listen").env("CLAUDE_CODE_SESSION_ID", "s1");
    let orphan = Orphan::held(&listen, Shape::Orphaned);
    assert!(
        orphan.says(LOOKED, 2) && orphan.alive(),
        "brain listen ended as it began"
    );
}

/// More than a pipe holds, on Linux and macOS.
#[cfg(unix)]
const BIG_REPLY: usize = 200_000;

/// Before setup, with no session, a listener only waits for its reader, and still ends.
#[test]
fn an_idle_listener_ends_when_its_parent_is_gone() {
    let h = Home::new();
    let mut listen = h.command();
    listen.arg("listen");
    Orphan::start(&listen).ends_with_its_parent("an idle brain listen");
}

/// The record of a call still queued is written before a server whose client
/// has gone exits, as it is at the end of its input.
#[test]
fn a_server_whose_parent_goes_still_writes_its_last_call_record() {
    let h = one_note();
    let gate = Gate::open(&h, "record");
    let env = [("BRAIN_TEST_RECORD_GATE", gate.path()), UNBOUNDED];
    let (command, err, modelled) =
        Mcp::command(&crate::built(), &h, "claude-code", &env, &[], "mcp.err");
    let (mut orphan, mut m) = Orphan::speaking(&command, &err, modelled);
    m.text("room_list", json!({}));
    written(&h, 1);
    gate.shut_now();
    m.text("due", json!({"within_days": 7}));
    assert!(gate.holds(&orphan), "the record was not queued");
    orphan.lose_parent();
    // Let go only once the server waits for it: one that does not ends with it held.
    assert!(
        orphan.says("waiting for records", 1),
        "the server ended with a record queued"
    );
    gate.let_go();
    assert!(orphan.ends(), "brain mcp outlived its parent");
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
    let gate = Gate::shut(&h, "judging");
    let env = [
        ("ORT_DYLIB_PATH", ort.as_str()),
        ("BRAIN_TEST_JUDGING_GATE", gate.path()),
        UNBOUNDED,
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
    // Its note written and its gap still held.
    assert!(gate.holds(&orphan), "the save was not begun");
    orphan.lose_parent();
    // Let go only once the server waits for it: one that does not ends with the gap open.
    assert!(
        orphan.says("waiting for calls", 1),
        "the server ended with a save running"
    );
    gate.let_go();
    assert!(orphan.ends(), "brain mcp outlived its parent");
    let gaps = h.run(&["gaps", "--json"]);
    assert!(!gaps.contains("garage"), "{gaps}");
}

/// A server spoken to through its parent, running a save held once its note is written, and what
/// holds it. It runs into none of its bounds as it ends, unless `bounded`.
fn saving(h: &Home, bounded: bool, env: &[(&str, &str)]) -> (Orphan, Mcp, PathBuf, Gate) {
    let gate = Gate::shut(h, "judging");
    let mut env = env.to_vec();
    env.push(("BRAIN_TEST_JUDGING_GATE", gate.path()));
    if !bounded {
        env.push(UNBOUNDED);
    }
    let (command, err, modelled) =
        Mcp::command(&crate::built(), h, "claude-code", &env, &[], "mcp.err");
    let (orphan, mut m) = Orphan::speaking(&command, &err, modelled);
    m.send_call(
        "capture",
        json!({"text": "The van goes to the garage on Friday."}),
    );
    assert!(gate.holds(&orphan), "the save was not begun");
    (orphan, m, err, gate)
}

/// A call that reaches a server once it has seen its parent gone is never begun, so the exit
/// that follows the running save cannot cut it.
#[test]
fn a_call_arriving_after_the_parent_is_gone_is_not_begun() {
    let h = indexed(&[]);
    let (mut orphan, mut m, err, gate) = saving(&h, false, &[]);
    orphan.lose_parent();
    orphan.closes(&err);
    m.send_call_if_open("capture", json!({"text": "Quotes hold for 30 days."}));
    // The running save is let go once the server has said what it does with the late one.
    assert!(late_calls_taken(&orphan, 1), "the server ended too soon");
    gate.let_go();
    assert!(orphan.ends(), "brain mcp outlived its parent");
    assert_eq!(h.inbox().len(), 1, "{:?}", h.inbox());
}

/// Waits for a server that began one call to have begun or held `late` more. False when it ended
/// first.
fn late_calls_taken(orphan: &Orphan, late: usize) -> bool {
    orphan.comes_to("the server to take the late calls", || {
        orphan.said("call begun") + orphan.said("call held") > late
    })
}

/// An idle server whose parent goes says it is closing before it exits, though nothing is left
/// to wait for. Its line is held so that an exit that did not wait for it comes first.
#[test]
fn an_idle_server_says_it_is_closing_before_it_exits() {
    let h = indexed(&[]);
    let gate = Gate::shut(&h, "saying");
    let env = [("BRAIN_TEST_SAYING_GATE", gate.path()), UNBOUNDED];
    let (command, err, modelled) =
        Mcp::command(&crate::built(), &h, "claude-code", &env, &[], "mcp.err");
    let (mut orphan, _m) = Orphan::speaking(&command, &err, modelled);
    orphan.lose_parent();
    assert!(
        gate.holds(&orphan) && orphan.says("waiting for a line", 1),
        "the server ended with its line unsaid"
    );
    gate.let_go();
    assert!(orphan.ends(), "brain mcp outlived its parent");
    let said = fs::read_to_string(&err).unwrap();
    assert!(said.contains("has gone; no new call starts"), "{said:?}");
}

/// Calls that arrive once the server is closing wait for its exit on no thread of their own: a
/// burst of them neither parks a thread each nor holds the runtime's end.
#[cfg(target_os = "linux")]
#[test]
fn calls_arriving_once_closing_take_no_thread() {
    let h = indexed(&[]);
    let (mut orphan, mut m, err, gate) = saving(&h, false, &[]);
    orphan.lose_parent();
    orphan.closes(&err);
    let threads = || threads_of(orphan.pid);
    let before = threads();
    for _ in 0..LATE_CALLS {
        m.send_call_if_open("due", json!({"within_days": 7}));
    }
    // Each has been given a thread by now, if it is to have one.
    assert!(
        late_calls_taken(&orphan, LATE_CALLS),
        "the server ended too soon"
    );
    let after = threads();
    gate.let_go();
    assert!(
        after < before + LATE_CALLS / 2,
        "{before} threads before {LATE_CALLS} late calls, {after} after"
    );
    assert!(orphan.ends(), "brain mcp outlived its parent");
}

/// Calls sent to a closing server at once.
#[cfg(target_os = "linux")]
const LATE_CALLS: usize = 20;

/// A call that never ends holds a server whose parent has gone for at most its bound.
#[test]
fn a_call_that_never_ends_does_not_hold_a_server_past_its_bound() {
    let h = indexed(&[]);
    // Never let go.
    let (mut orphan, _m, _, _gate) = saving(&h, true, &[]);
    orphan.lose_parent();
    // About 30 s on. Held by the call it would never end.
    assert!(orphan.ends(), "a call held the server past its bound");
}

/// A call running in this server when the parent goes is answered in full before the server
/// ends. Answers nobody reads fill the pipe to the client first, so the reply is still waiting to
/// be written when the call has ended, and a server that took the call as done then would end
/// with it unwritten.
#[cfg(unix)]
#[test]
fn a_call_in_flight_when_the_parent_goes_is_answered_in_full() {
    let h = indexed(&[]);
    let stopping = Gate::shut(&h, "stopping");
    let env = [("BRAIN_TEST_STOPPING_GATE", stopping.path())];
    let (mut orphan, mut m, _, gate) = saving(&h, false, &env);
    let saved = m.next_id() - 1;
    for _ in 0..UNREAD_LISTS {
        m.send_list();
    }
    orphan.lose_parent();
    assert!(
        orphan.says("waiting for calls", 1),
        "the server ended with a save running"
    );
    gate.let_go();
    // The save has ended, its reply behind the full pipe. A server that has nothing left to do
    // for it ends here.
    assert!(
        stopping.holds(&orphan),
        "the server ended with the save not answered"
    );
    let reply = m.reply_to(saved);
    assert!(reply["result"].is_object(), "{reply}");
    stopping.let_go();
    // And what it still writes as it stops is waited for.
    assert!(
        orphan.says("waiting for the service", 1),
        "the server ended with its replies being written"
    );
    m.read_until_closed();
    assert!(orphan.ends(), "brain mcp outlived its parent");
}

/// A server whose client holds its output open and never reads it still ends when its parent
/// goes: the replies waiting behind the full pipe are waited on only so long.
#[cfg(unix)]
#[test]
fn a_server_whose_replies_are_never_read_ends_when_its_parent_goes() {
    let h = indexed(&[]);
    let gate = Gate::shut(&h, "judging");
    let env = [("BRAIN_TEST_JUDGING_GATE", gate.path())];
    let (command, err, modelled) =
        Mcp::command(&crate::built(), &h, "claude-code", &env, &[], "mcp.err");
    let (mut orphan, mut m) = Orphan::speaking(&command, &err, modelled);
    for _ in 0..UNREAD_LISTS {
        m.send_list();
    }
    // A server reads its input in order, so with this save begun it has every list to answer.
    m.send_call(
        "capture",
        json!({"text": "The van goes to the garage on Friday."}),
    );
    assert!(gate.holds(&orphan), "the save was not begun");
    gate.let_go();
    orphan.lose_parent();
    assert!(orphan.ends(), "replies never read held the server");
    let read = m.read_until_closed().len();
    assert!(read < UNREAD_LISTS, "all {read} replies fitted the pipe");
}

/// Lists of the tools, unread, that fill the pipe to the client many times over.
#[cfg(unix)]
const UNREAD_LISTS: usize = 40;

/// A call the client gave up on is never answered, and holds a server whose parent goes no
/// longer than it runs.
#[cfg(unix)]
#[test]
fn a_call_given_up_on_does_not_hold_a_server_whose_parent_goes() {
    let h = indexed(&[]);
    let (mut orphan, mut m, _, gate) = saving(&h, false, &[]);
    m.cancel(m.next_id() - 1);
    // Answered after the cancel was read, so the save ends given up on.
    m.request("tools/list", json!({}));
    gate.let_go();
    written(&h, 1);
    orphan.lose_parent();
    // Waiting on a reply never to be written, it would not end.
    assert!(orphan.ends(), "a call given up on held the server");
}

/// A server whose replies cannot be written, its client killed, ends when its parent goes once
/// its calls have ended.
#[cfg(unix)]
#[test]
fn a_server_whose_replies_cannot_be_written_ends_when_its_parent_goes() {
    let h = indexed(&[]);
    let (mut orphan, mut m, _, gate) = saving(&h, false, &[]);
    m.stop_reading();
    orphan.lose_parent();
    assert!(
        orphan.says("waiting for calls", 1),
        "the server ended with a save running"
    );
    gate.let_go();
    assert!(
        orphan.ends(),
        "a reply that could not be written held the server"
    );
}

/// A list of the tools handed on and lost as the server closes is not asked again, and does not
/// hold the server.
#[cfg(unix)]
#[test]
fn a_list_handed_on_and_lost_as_the_server_closes_does_not_hold_it() {
    let h = indexed(&[("a.md", "mailbox\n")]);
    let (mut orphan, mut m, bin, err) = installed(&h, &[UNBOUNDED]);
    let newer = h.home.path().join("lost");
    install_stand_in(&bin, &newer, &[("HOLD_LIST", "1"), ("FAIL_AT", "1")]);
    m.send_list();
    wait_for("the list to be handed on", || {
        read(&newer, "calls.count") == "1"
    });
    orphan.lose_parent();
    orphan.closes(&err);
    // Lost now that the server is closing.
    fs::write(newer.join("go"), "").unwrap();
    assert!(orphan.ends(), "a list lost as the server closed held it");
    assert_eq!(read(&newer, "spawns.count"), "1");
}

/// A server run from the installed brain and spoken to through its parent, the install's `bin`
/// folder, and the server's stderr.
#[cfg(unix)]
fn installed(h: &Home, env: &[(&str, &str)]) -> (Orphan, Mcp, PathBuf, PathBuf) {
    let (exe, bin) = installed_brain(h);
    let (command, err, modelled) = Mcp::command(&exe, h, "other", env, &[], "mcp.err");
    let (orphan, m) = Orphan::speaking(&command, &err, modelled);
    (orphan, m, bin, err)
}

/// The newer brain an update put in place, which a server hands its calls to, is ended with the
/// server when the parent goes, even one that does not end when its input closes.
#[cfg(unix)]
#[test]
fn a_newer_brain_calls_are_handed_to_ends_with_a_server_whose_parent_goes() {
    let h = indexed(&[("a.md", "mailbox\n")]);
    let (mut orphan, mut m, bin, _) = installed(&h, &[]);
    let newer = h.home.path().join("stubborn");
    install_stand_in(&bin, &newer, &[("IGNORE_EOF", "1")]);
    assert_eq!(m.text("room_own", json!({})).0, "stand-in ok");
    orphan.lose_parent();
    assert!(orphan.ends(), "brain mcp outlived its parent");
    assert!(
        !stand_in_alive(&newer),
        "the newer brain outlived the server"
    );
}

/// Input that ends as the parent goes, as when an app quits: the server's own end, which gives a
/// newer brain a moment to go before it kills it, is not cut short by the watch on the parent.
#[cfg(unix)]
#[test]
fn a_newer_brain_is_ended_when_input_ends_as_the_parent_goes() {
    let h = indexed(&[("a.md", "mailbox\n")]);
    let gate = Gate::shut(&h, "grace");
    let (mut orphan, mut m, bin, _) =
        installed(&h, &[("BRAIN_TEST_MCP_CHILD_GRACE_GATE", gate.path())]);
    let newer = h.home.path().join("stubborn");
    install_stand_in(&bin, &newer, &[("IGNORE_EOF", "1")]);
    assert_eq!(m.text("room_own", json!({})).0, "stand-in ok");
    m.hang_up();
    // The server's own end has come to the newer brain, which has yet to go.
    assert!(
        gate.holds(&orphan),
        "the server ended before the newer brain"
    );
    orphan.lose_parent();
    // A watch still on the parent now ends the server under that end.
    assert!(
        orphan.says("parent no longer watched", 1),
        "the watch cut the server's own end short"
    );
    gate.let_go();
    assert!(orphan.ends(), "brain mcp outlived its parent");
    assert!(
        !stand_in_alive(&newer),
        "the newer brain outlived the server"
    );
}

/// A call handed to the newer brain is a call running until its reply is written: one in flight
/// when the parent goes is answered in full before the server ends, and one that arrives once it
/// is closing is never handed on. The reply is more than a pipe holds and is read only once the
/// newer brain has given it, so a server that took the call as done when it had the answer, not
/// when it had written it, ends with the reply cut.
#[cfg(unix)]
#[test]
fn a_call_handed_on_is_answered_and_none_is_handed_on_once_closing() {
    let h = indexed(&[("a.md", "mailbox\n")]);
    let stopping = Gate::shut(&h, "stopping");
    let env = [("BRAIN_TEST_STOPPING_GATE", stopping.path()), UNBOUNDED];
    let (mut orphan, mut m, bin, err) = installed(&h, &env);
    let newer = h.home.path().join("slow");
    install_stand_in(
        &bin,
        &newer,
        &[("HOLD_CALL", "1"), ("BIG_REPLY", &BIG_REPLY.to_string())],
    );
    let first = m.next_id();
    m.send_call("room_own", json!({}));
    wait_for("the call to be handed on", || {
        read(&newer, "calls.count") == "1"
    });
    orphan.lose_parent();
    orphan.closes(&err);
    m.send_call_if_open("room_own", json!({}));
    // The newer brain answers once the server has said what it does with the late call.
    assert!(late_calls_taken(&orphan, 1), "the server ended too soon");
    fs::write(newer.join("go"), "").unwrap();
    wait_for("the newer brain to reply", || {
        !read(&newer, "replied").is_empty()
    });
    // The call has ended, and its reply does not fit the pipe. A server that has nothing left to
    // do for it ends here.
    assert!(
        stopping.holds(&orphan),
        "the server ended with the reply unwritten"
    );
    let reply = m.reply_to(first);
    let text = reply["result"]["content"][0]["text"].as_str().unwrap();
    assert!(
        text == "o".repeat(BIG_REPLY),
        "the reply was cut: {} bytes",
        text.len()
    );
    stopping.let_go();
    m.read_until_closed();
    assert!(orphan.ends(), "brain mcp outlived its parent");
    assert_eq!(read(&newer, "calls.count"), "1");
}

/// A server whose stderr is a pipe that something holds and nothing drains still ends when its
/// parent goes: what it says as it closes cannot hold it.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_server_whose_stderr_is_full_still_ends_when_its_parent_goes() {
    let h = Home::new();
    h.init();
    full_stderr_ends(&h, false, End::ParentGoes);
}

/// `a_server_whose_stderr_is_full_still_ends_when_its_parent_goes`, with a call's record still
/// waiting for a busy store, which the server says it left unwritten on its way out.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_server_whose_stderr_is_full_and_store_is_busy_still_ends() {
    let h = one_note();
    full_stderr_ends(&h, true, End::ParentGoes);
}

/// `a_server_whose_stderr_is_full_still_ends_when_its_parent_goes`, with a call record left
/// unwritten, which the server says on its way out.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_server_whose_stderr_is_full_still_ends_with_a_record_unwritten() {
    let h = one_note();
    // A store that will not open records nothing.
    fs::create_dir_all(h.home.path().join("data").join(brain_reflex::TRACES)).unwrap();
    full_stderr_ends(&h, false, End::ParentGoes);
}

/// A server whose input ends with a call record left unwritten, and whose stderr is full, still
/// ends: its parent is there, so no watch would end it, and what it says cannot hold it.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_server_whose_input_ends_with_its_stderr_full_and_a_record_unwritten_still_ends() {
    let h = one_note();
    // A store that will not open records nothing.
    fs::create_dir_all(h.home.path().join("data").join(brain_reflex::TRACES)).unwrap();
    full_stderr_ends(&h, false, End::InputEnds);
}

/// How a server is brought to its end.
#[cfg(any(target_os = "linux", target_os = "macos"))]
enum End {
    ParentGoes,
    InputEnds,
}

/// Records left unwritten while stderr is full, each said, hold one thread between them, not one
/// each.
#[cfg(target_os = "linux")]
#[test]
fn records_left_unwritten_with_stderr_full_hold_one_thread() {
    let h = one_note();
    let err = FullErr::new(&h);
    let (command, _, modelled) =
        Mcp::command(&crate::built(), &h, "claude-code", &[], &[], "mcp.err");
    let (orphan, mut m) = Orphan::speaking_to(&command, err.stderr(), modelled);
    err.fill();
    // A store that will not open records nothing, and says so.
    fs::create_dir_all(h.home.path().join("data").join(brain_reflex::TRACES)).unwrap();
    let threads = || threads_of(orphan.pid);
    m.text("room_list", json!({}));
    // Said to be unwritten by then, on whatever thread says it.
    assert!(orphan.says(RECORDED, 1), "brain mcp ended");
    let before = threads();
    for _ in 0..UNWRITTEN {
        m.text("room_list", json!({}));
    }
    assert!(orphan.says(RECORDED, 1 + UNWRITTEN), "brain mcp ended");
    let after = threads();
    assert!(
        after < before + UNWRITTEN / 2,
        "{before} threads before {UNWRITTEN} records left unwritten, {after} after"
    );
}

/// What a server says in its steps once it is done with a call's record, written or not.
#[cfg(any(target_os = "linux", target_os = "macos"))]
const RECORDED: &str = "record done";

/// Calls whose records are left unwritten.
#[cfg(target_os = "linux")]
const UNWRITTEN: usize = 10;

/// How many threads the process `pid` runs.
#[cfg(target_os = "linux")]
fn threads_of(pid: u32) -> usize {
    let status = fs::read_to_string(format!("/proc/{pid}/status"))
        .unwrap_or_else(|e| panic!("process {pid} ended before its threads were counted: {e}"));
    status
        .lines()
        .find_map(|l| l.strip_prefix("Threads:"))
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

/// A line held by a full stderr past its wait leaves the lines after it nothing to wait for, and
/// once stderr drains, lines are said again.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn lines_held_by_a_full_stderr_are_dropped_until_it_drains() {
    let h = one_note();
    let err = FullErr::new(&h);
    let (command, _, modelled) =
        Mcp::command(&crate::built(), &h, "claude-code", &[], &[], "mcp.err");
    let (orphan, mut m) = Orphan::speaking_to(&command, err.stderr(), modelled);
    err.fill();
    // A store that will not open records nothing, and says so.
    fs::create_dir_all(h.home.path().join("data").join(brain_reflex::TRACES)).unwrap();
    // Its line is held past its wait.
    m.text("room_list", json!({}));
    assert!(orphan.says(RECORDED, 1), "brain mcp ended");
    for _ in 0..HELD_CALLS {
        m.text("room_list", json!({}));
    }
    assert!(orphan.says(RECORDED, 1 + HELD_CALLS), "brain mcp ended");
    // Only the held line was waited for.
    assert_eq!(orphan.said("waiting for a line"), 1);
    // The held line, written once there is room.
    let mut read = String::new();
    let said = |read: &str| read.matches("was not traced").count();
    wait_for("the held line", || {
        read.push_str(&err.drain());
        said(&read) > 0
    });
    let held = said(&read);
    // The held line can be read before the thread has said it is free, so a call's line can
    // still be dropped just after: calls go on until one is said.
    wait_for("a line said once stderr drained", || {
        m.text("room_list", json!({}));
        read.push_str(&err.drain());
        said(&read) > held
    });
}

/// Calls whose lines come while one is held.
#[cfg(any(target_os = "linux", target_os = "macos"))]
const HELD_CALLS: usize = 5;

/// A FIFO for a server's stderr, held open by a reader that never reads, so it fills.
#[cfg(any(target_os = "linux", target_os = "macos"))]
struct FullErr {
    fifo: PathBuf,
    reader: fs::File,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl FullErr {
    fn new(h: &Home) -> FullErr {
        let fifo = h.home.path().join("err.fifo");
        assert!(
            Command::new("mkfifo")
                .arg(&fifo)
                .status()
                .unwrap()
                .success()
        );
        // Opened first, so the opens to write to it do not wait.
        let reader = FullErr::open(&fifo, false);
        FullErr { fifo, reader }
    }

    /// An open of the FIFO that does not wait, to write to it when `write`.
    fn open(fifo: &Path, write: bool) -> fs::File {
        use std::os::unix::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .read(!write)
            .write(write)
            .custom_flags(libc::O_NONBLOCK)
            .open(fifo)
            .unwrap()
    }

    /// The server's stderr.
    fn stderr(&self) -> Stdio {
        fs::OpenOptions::new()
            .write(true)
            .open(&self.fifo)
            .unwrap()
            .into()
    }

    /// Reads what the FIFO holds now, without waiting for more.
    fn drain(&self) -> String {
        use std::io::{ErrorKind, Read};
        let mut held = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            match (&self.reader).read(&mut buf) {
                Ok(0) => break,
                Ok(n) => held.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) => panic!("{e}"),
            }
        }
        String::from_utf8_lossy(&held).into_owned()
    }

    /// Fills the FIFO through an open of its own, which alone does not wait.
    fn fill(&self) {
        use std::io::{ErrorKind, Write};
        let mut fill = FullErr::open(&self.fifo, true);
        for size in [4096, 1] {
            loop {
                match fill.write(&vec![b'.'; size]) {
                    Ok(_) => {}
                    Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                    Err(e) => panic!("{e}"),
                }
            }
        }
    }
}

/// Speaks to a server at home `h` once, with its store held when `busy`, fills its stderr, and
/// brings it to its `end`.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn full_stderr_ends(h: &Home, busy: bool, end: End) {
    let err = FullErr::new(h);
    let (command, _, modelled) =
        Mcp::command(&crate::built(), h, "claude-code", &[], &[], "mcp.err");
    let (mut orphan, mut m) = Orphan::speaking_to(&command, err.stderr(), modelled);
    let held = busy.then(|| {
        m.text("room_list", json!({}));
        written(h, 1);
        let held = db(h);
        held.execute_batch("BEGIN IMMEDIATE").unwrap();
        held
    });
    m.text("room_list", json!({}));
    err.fill();
    match end {
        End::ParentGoes => orphan.lose_parent(),
        End::InputEnds => m.hang_up(),
    }
    assert!(orphan.ends(), "brain mcp did not end, held by its stderr");
    drop(held);
}

/// A record left unwritten because its store would not open, said while stderr is full, does not
/// hold the records of the calls after it.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_store_that_would_not_open_with_stderr_full_does_not_hold_the_next_record() {
    let h = one_note();
    let traces = h.home.path().join("data").join(brain_reflex::TRACES);
    next_record_written(&h, || {
        // A store that will not open records nothing, and says so.
        fs::create_dir_all(&traces).unwrap();
        move || fs::remove_dir(&traces).unwrap()
    });
}

/// A record left unwritten because its store stayed busy, said while stderr is full, does not
/// hold the records of the calls after it.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_store_that_stayed_busy_with_stderr_full_does_not_hold_the_next_record() {
    let h = one_note();
    Mcp::start(&h).text("room_list", json!({}));
    written(&h, 1);
    let held = db(&h);
    next_record_written(&h, || {
        held.execute_batch("BEGIN IMMEDIATE").unwrap();
        move || held.execute_batch("COMMIT").unwrap()
    });
}

/// Speaks to a server whose stderr is full: one call while `refuse` keeps its record from being
/// written, then, once that record has been given up on and what `refuse` gave has let the store
/// be, a call whose record is written.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn next_record_written<F: FnOnce()>(h: &Home, refuse: impl FnOnce() -> F) {
    let before = crate::calls::calls(h).len();
    let err = FullErr::new(h);
    let (command, _, modelled) =
        Mcp::command(&crate::built(), h, "claude-code", &[], &[], "mcp.err");
    let (orphan, mut m) = Orphan::speaking_to(&command, err.stderr(), modelled);
    err.fill();
    let let_be = refuse();
    m.text("room_list", json!({}));
    assert!(orphan.says(RECORDED, 1), "brain mcp ended");
    let_be();
    m.text("due", json!({"within_days": 7}));
    let listed = written(h, before + 1);
    assert!(
        listed.iter().any(|c| c["args"]["within_days"] == 7),
        "{listed:?}"
    );
}

/// A newer brain that holds a call, whose own wait for it is longer than a closing server's bound,
/// does not hold the server past that bound.
#[cfg(unix)]
#[test]
fn a_server_ends_at_its_bound_while_a_newer_brain_holds_a_call() {
    let h = indexed(&[("a.md", "mailbox\n")]);
    let (mut orphan, mut m, bin, _) =
        installed(&h, &[("BRAIN_TEST_MCP_CHILD_TIMEOUT_MS", "3600000")]);
    let newer = h.home.path().join("hung");
    install_stand_in(&bin, &newer, &[("HOLD_CALL", "1")]);
    m.send_call("room_own", json!({}));
    wait_for("the call to be handed on", || {
        read(&newer, "calls.count") == "1"
    });
    orphan.lose_parent();
    // About 30 s on. Held by the call, which is never let go, it would not end.
    let ended = orphan.ends();
    kill(read(&newer, "child.pid").parse().unwrap());
    assert!(ended, "a newer brain's call held the server past its bound");
}

/// Outside Unix, `brain mcp --hand-over` waits as the served brain's parent: it ends with the app,
/// and the served brain, watching it, with it.
#[cfg(windows)]
#[test]
fn a_stand_in_ends_when_its_app_goes() {
    let h = Home::new();
    h.init();
    installed_brain(&h);
    let mut mcp = h.command();
    mcp.args(["mcp", "--door", "claude-desktop", "--hand-over"]);
    let mut orphan = Orphan::start(&mcp);
    let served = child_of(orphan.pid, "brain.exe");
    // Each has looked at its parent and gone on, or ended.
    wait_for("the stand-in and the served brain to look", || {
        [orphan.pid, served]
            .iter()
            .all(|pid| orphan.said_by(*pid, LOOKED) >= 2 || !alive(*pid))
    });
    let both = orphan.alive() && alive(served);
    orphan.lose_parent();
    let stand_in_ended = orphan.ends();
    let end = Instant::now() + STUCK;
    while alive(served) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50));
    }
    let served_ended = !alive(served);
    if !served_ended {
        kill(served);
    }
    assert!(
        both,
        "the stand-in or the served brain ended with its app still there"
    );
    assert!(stand_in_ended, "the stand-in outlived its app");
    assert!(served_ended, "the served brain outlived its app");
}
