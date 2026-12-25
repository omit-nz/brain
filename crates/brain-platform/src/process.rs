//! Handing this process over to another program, hearing what one says within a time, and whether
//! whoever reads this process is still there.

use std::ffi::{OsStr, OsString};
use std::io::{self, Read};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Starts `program` with `args`, its standard streams on nothing, so it outlives the process that
/// started it and holds no pipe of it; on Unix in a process group of its own, so a signal to the
/// starter's group does not reach it. It keeps the user, the login session, the environment and
/// the working folder. A thread reaps it while this process lives; once this process is gone, the
/// system does.
pub fn detach(program: &Path, args: &[&OsStr]) -> io::Result<()> {
    let mut c = Command::new(program);
    c.args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut c, 0);
    let mut child = c.spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Runs `program` with `args` in place of this process, so whoever started this one (an AI app
/// speaking MCP over stdin and stdout) talks to `program` directly. On Unix the process image is
/// replaced; elsewhere `program` runs as a child and this process exits with its code. Returns
/// only when `program` could not be started.
pub fn replace(program: &Path, args: &[OsString]) -> io::Error {
    replace_with(program, args, &[])
}

/// `replace`, with `envs` added to the environment `program` inherits.
pub fn replace_with(program: &Path, args: &[OsString], envs: &[(&str, OsString)]) -> io::Error {
    let mut command = Command::new(program);
    command
        .args(args)
        .envs(envs.iter().map(|(key, value)| (key, value)));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.exec()
    }
    #[cfg(not(unix))]
    {
        match command.status() {
            Ok(status) => std::process::exit(status.code().unwrap_or(1)),
            Err(e) => e,
        }
    }
}

const POLL: Duration = Duration::from_millis(20);
/// How long the output of a program that has ended may stay open.
const DRAIN: Duration = Duration::from_secs(2);

/// How `command` ended and what it wrote to its output, at most `cap` bytes. It reads nothing and
/// its errors are dropped. One still running after `limit` is killed, an error of kind `TimedOut`.
/// On Unix what it started is killed with it, however it ends; Windows kills the program alone.
pub fn output_within(
    mut command: Command,
    limit: Duration,
    cap: u64,
) -> io::Result<(ExitStatus, Vec<u8>)> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let until = Instant::now() + limit;
    let mut child = command.spawn()?;
    let stdout = child.stdout.take();
    // Read as it is written, so an answer past the pipe's buffer does not hold the program. Not
    // joined: what left the group may hold the output open for good.
    let (said, heard) = mpsc::channel();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let read = stdout.map_or(Ok(0), |s| s.take(cap + 1).read_to_end(&mut out));
        let _ = said.send(read.map(|_| out));
    });
    let ended = loop {
        match has_ended(&mut child) {
            Ok(false) if Instant::now() < until => std::thread::sleep(POLL),
            ended => break ended,
        }
    };
    kill(&mut child);
    let status = child.wait()?;
    if !ended? {
        return Err(io::ErrorKind::TimedOut.into());
    }
    let out = heard
        .recv_timeout(DRAIN)
        .map_err(|_| io::Error::other("its output was left open"))??;
    if out.len() as u64 > cap {
        return Err(io::Error::other(format!("it wrote over {cap} bytes")));
    }
    Ok((status, out))
}

/// Asked without reaping it, so its group is still its own when that is killed.
#[cfg(unix)]
fn has_ended(child: &mut Child) -> io::Result<bool> {
    use rustix::process::{WaitId, WaitIdOptions, waitid};
    let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
    Ok(waitid(WaitId::Pid(pid(child)?), options)?.is_some())
}

#[cfg(unix)]
fn kill(child: &mut Child) {
    use rustix::process::{Signal, kill_process_group};
    // The group may be gone already, which is what this wants.
    let _ = pid(child).map(|pid| kill_process_group(pid, Signal::KILL));
}

#[cfg(unix)]
fn pid(child: &Child) -> io::Result<rustix::process::Pid> {
    let raw = i32::try_from(child.id()).map_err(io::Error::other)?;
    rustix::process::Pid::from_raw(raw).ok_or_else(|| io::ErrorKind::NotFound.into())
}

#[cfg(not(unix))]
fn has_ended(child: &mut Child) -> io::Result<bool> {
    Ok(child.try_wait()?.is_some())
}

#[cfg(not(unix))]
fn kill(child: &mut Child) {
    // One that has ended cannot be killed, which is what this wants.
    let _ = child.kill();
}

/// Whether the reader at the other end of `fd`, a pipe this process writes, has gone, asked
/// without waiting and without writing.
#[cfg(unix)]
pub fn reader_gone(fd: impl std::os::fd::AsFd) -> bool {
    use rustix::event::{PollFd, PollFlags, poll};
    let mut fds = [PollFd::new(&fd, PollFlags::OUT)];
    let now = rustix::event::Timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    poll(&mut fds, Some(&now)).is_ok()
        && fds[0].revents().intersects(PollFlags::HUP | PollFlags::ERR)
}

/// Windows says a reader has gone only when a write fails.
#[cfg(not(unix))]
pub fn reader_gone<T>(_: T) -> bool {
    false
}

/// The process that started this one, to hand to `orphaned` later.
#[cfg(unix)]
pub fn parent() -> i32 {
    rustix::process::getppid().map_or(0, |p| p.as_raw_nonzero().get())
}

/// Whether the process that started this one, as `parent` said at the start, has gone: Unix hands
/// a process its parent's children when it dies, so the parent id changes.
#[cfg(unix)]
pub fn orphaned(started_under: i32) -> bool {
    parent() != started_under
}

/// Windows leaves a child's parent id as it was, so a child never learns its parent is gone.
#[cfg(not(unix))]
pub fn parent() -> i32 {
    0
}

#[cfg(not(unix))]
pub fn orphaned(_: i32) -> bool {
    false
}

/// A command for an AI tool found on PATH. Rust looks for `name.exe` alone on Windows, so a tool
/// npm installs as `name.cmd` (Codex, Gemini CLI) is found here.
pub fn tool(program: impl AsRef<OsStr>) -> Command {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let exts: &[&str] = if cfg!(windows) {
        &["exe", "cmd", "bat"]
    } else {
        &[]
    };
    Command::new(on_path(program.as_ref(), &path, exts))
}

/// The first `program.<ext>` in a folder of `path`, trying `exts` in order, or `program` as given.
fn on_path(program: &OsStr, path: &OsStr, exts: &[&str]) -> OsString {
    for dir in std::env::split_paths(path) {
        for ext in exts {
            let mut name = program.to_os_string();
            name.push(".");
            name.push(ext);
            let found = dir.join(name);
            if found.is_file() {
                return found.into_os_string();
            }
        }
    }
    program.to_os_string()
}

#[cfg(test)]
mod tool_tests {
    use super::*;
    use crate::fs::{Privacy, write_atomic};

    fn put(dir: &Path, name: &str, text: &str) {
        write_atomic(dir, Path::new(name), text.as_bytes(), Privacy::Normal).unwrap();
    }

    const ALL: &[&str] = &["exe", "cmd", "bat"];

    #[test]
    fn a_cmd_shim_is_found_when_exe_is_not() {
        let dir = tempfile::tempdir().unwrap();
        put(dir.path(), "codex.cmd", "");
        let path = std::env::join_paths([dir.path()]).unwrap();
        let found = on_path(OsStr::new("codex"), &path, ALL);
        assert_eq!(found, dir.path().join("codex.cmd").into_os_string());
    }

    #[test]
    fn exe_wins_over_cmd_in_the_same_folder() {
        let dir = tempfile::tempdir().unwrap();
        put(dir.path(), "codex.cmd", "");
        put(dir.path(), "codex.exe", "");
        let path = std::env::join_paths([dir.path()]).unwrap();
        let found = on_path(OsStr::new("codex"), &path, ALL);
        assert_eq!(found, dir.path().join("codex.exe").into_os_string());
    }

    #[test]
    fn the_first_folder_on_path_wins_over_a_later_exe() {
        let (first, later) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        put(first.path(), "codex.cmd", "");
        put(later.path(), "codex.exe", "");
        let path = std::env::join_paths([first.path(), later.path()]).unwrap();
        let found = on_path(OsStr::new("codex"), &path, ALL);
        assert_eq!(found, first.path().join("codex.cmd").into_os_string());
    }

    #[test]
    fn a_tool_that_is_not_there_stays_its_own_name() {
        let dir = tempfile::tempdir().unwrap();
        let path = std::env::join_paths([dir.path()]).unwrap();
        assert_eq!(
            on_path(OsStr::new("codex"), &path, &["exe", "cmd"]),
            OsString::from("codex")
        );
    }

    /// Fails if `tool` hands Rust the bare name, which finds only `codex.exe`. The program is a
    /// full path, which `on_path` keeps whole when the folder it joins is absolute.
    #[cfg(windows)]
    #[test]
    fn tool_runs_a_cmd_shim() {
        let dir = tempfile::tempdir().unwrap();
        let said = dir.path().join("said");
        put(
            dir.path(),
            "codex.cmd",
            &format!("@echo %* >> \"{}\"\r\n", said.display()),
        );
        let status = tool(dir.path().join("codex"))
            .args(["mcp", "add"])
            .status()
            .unwrap();
        assert!(status.success());
        assert!(std::fs::read_to_string(said).unwrap().contains("mcp add"));
    }
}

#[cfg(test)]
mod output_tests {
    use super::*;

    const LONG: Duration = Duration::from_secs(20);

    fn run(program: &str, args: &[&str], limit: Duration) -> io::Result<(ExitStatus, Vec<u8>)> {
        let mut command = Command::new(program);
        command.args(args);
        output_within(command, limit, 64)
    }

    #[test]
    fn a_program_is_heard_with_how_it_ended() {
        #[cfg(unix)]
        let (said, failed) = (
            run("/bin/echo", &["a; b $HOME"], LONG),
            run("/bin/sh", &["-c", "exit 3"], LONG),
        );
        #[cfg(windows)]
        let (said, failed) = (
            run("where.exe", &["where.exe"], LONG),
            run("where.exe", &["no-such-program"], LONG),
        );
        let (status, out) = said.unwrap();
        assert!(status.success());
        #[cfg(unix)]
        assert_eq!(out, b"a; b $HOME\n");
        #[cfg(windows)]
        assert!(String::from_utf8_lossy(&out).contains("where.exe"));
        let code = if cfg!(unix) { 3 } else { 1 };
        assert_eq!(failed.unwrap().0.code(), Some(code));
    }

    #[test]
    fn a_program_past_its_time_is_killed() {
        let began = Instant::now();
        let limit = Duration::from_millis(300);
        #[cfg(unix)]
        let late = run("/bin/sh", &["-c", "sleep 30; echo late"], limit);
        #[cfg(windows)]
        let late = run("waitfor.exe", &["BrainNeverSaysThis"], limit);
        assert_eq!(late.unwrap_err().kind(), io::ErrorKind::TimedOut);
        assert!(began.elapsed() < LONG);
    }

    #[cfg(unix)]
    #[test]
    fn what_a_program_leaves_running_is_killed_and_holds_no_answer() {
        let began = Instant::now();
        let (_, out) = run("/bin/sh", &["-c", "sleep 30 & echo $!"], LONG).unwrap();
        assert!(began.elapsed() < Duration::from_secs(10));
        let left: i32 = String::from_utf8(out).unwrap().trim().parse().unwrap();
        let left = rustix::process::Pid::from_raw(left).unwrap();
        // A killed orphan is there until its new parent reaps it.
        while rustix::process::test_kill_process(left).is_ok() {
            assert!(began.elapsed() < LONG, "{left:?} still runs");
            std::thread::sleep(POLL);
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_answer_over_the_cap_is_an_error() {
        let long = "x".repeat(64);
        assert!(run("/bin/echo", &[&long], LONG).is_err());
        assert!(run("/bin/echo", &["-n", &long], LONG).is_ok());
    }
}
