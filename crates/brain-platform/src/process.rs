//! Handing this process over to another program, running a child to its end, and whether whoever
//! reads this process is still there.

use std::ffi::OsString;
use std::io::{self, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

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
        match spawn_alone(&mut command).and_then(|mut child| child.wait()) {
            Ok(status) => std::process::exit(status.code().unwrap_or(1)),
            Err(e) => e,
        }
    }
}

/// A request that this process end: on Unix SIGTERM, which `brain stop` sends through launchd,
/// SIGINT from Ctrl-C, or SIGHUP from a closed terminal. While a `Hold` lasts, a request only
/// marks itself `asked`, so the holder can stop what it started; at any other time, and once a
/// hold ends after one came, the process ends as the request would end it. A signal this process
/// was started ignoring, as `nohup` ignores SIGHUP, stays ignored.
pub struct EndRequest {
    /// The signal that asked, 0 until one did.
    asked: Arc<AtomicUsize>,
    at_once: Arc<AtomicBool>,
}

/// Whether `signal` is ignored, as this process was started or has set it.
#[cfg(unix)]
fn ignored(signal: std::ffi::c_int) -> io::Result<bool> {
    let mut held = std::mem::MaybeUninit::<libc::sigaction>::uninit();
    // SAFETY: with no new action given, `sigaction` only writes the current one into `held`.
    if unsafe { libc::sigaction(signal, std::ptr::null(), held.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `sigaction` succeeded, so it wrote the whole struct.
    Ok(unsafe { held.assume_init() }.sa_sigaction == libc::SIG_IGN)
}

/// Defers an `EndRequest` while it lives.
pub struct Hold<'a>(&'a EndRequest);

impl EndRequest {
    /// Windows sends no SIGTERM: a stopped program there is ended outright.
    pub fn listen() -> io::Result<EndRequest> {
        let request = EndRequest {
            asked: Arc::new(AtomicUsize::new(0)),
            at_once: Arc::new(AtomicBool::new(true)),
        };
        #[cfg(unix)]
        for signal in [
            signal_hook::consts::SIGTERM,
            signal_hook::consts::SIGINT,
            signal_hook::consts::SIGHUP,
        ] {
            if ignored(signal)? {
                continue;
            }
            signal_hook::flag::register_conditional_default(signal, request.at_once.clone())?;
            signal_hook::flag::register_usize(signal, request.asked.clone(), signal as usize)?;
        }
        Ok(request)
    }

    pub fn asked(&self) -> bool {
        self.asked.load(Ordering::SeqCst) != 0
    }

    pub fn hold(&self) -> Hold<'_> {
        self.at_once.store(false, Ordering::SeqCst);
        Hold(self)
    }
}

impl Drop for Hold<'_> {
    fn drop(&mut self) {
        self.0.at_once.store(true, Ordering::SeqCst);
        // A request the holder did not get to is not lost.
        #[cfg(unix)]
        if self.0.asked() {
            let signal = self.0.asked.load(Ordering::SeqCst) as std::ffi::c_int;
            signal_hook::low_level::emulate_default_handler(signal)
                .expect("every signal an end request listens for has a default action");
        }
    }
}

/// The most standard output `run_child` keeps before it ends the run.
pub const OUTPUT_CAP_BYTES: usize = 64 * 1024 * 1024;

/// Where a child's standard error goes: nowhere, or to this process's own.
pub enum Stderr {
    Drop,
    Inherit,
}

#[derive(Debug)]
pub enum Ended {
    Exit(i32),
    Signal,
    TimedOut,
    TooMuchOutput,
}

/// How a child ended, and what it printed; `stdout` is empty unless it ended by itself.
pub struct Ran {
    pub ended: Ended,
    pub stdout: Vec<u8>,
}

/// Ends a run of `run_child` from another thread, as its time limit does: a run going on is
/// killed and its folder removed, and one not started yet is refused. Once the run is over it
/// does nothing.
#[derive(Clone, Default)]
pub struct Stop(Arc<Mutex<Running>>);

#[derive(Default)]
enum Running {
    #[default]
    NotYet,
    Child(Child, tempfile::TempDir),
    Over,
}

impl Stop {
    pub fn now(&self) {
        if let Running::Child(child, folder) = std::mem::replace(&mut *self.lock(), Running::Over) {
            kill(child, folder);
        }
    }

    fn lock(&self) -> MutexGuard<'_, Running> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Runs `command[0]` with the rest as its arguments, no shell, with only `envs` for an
/// environment, nothing on its standard input and a new empty folder of its own as its working
/// folder, removed after the run. Past `limit`, past `OUTPUT_CAP_BYTES` of output, or on `stop`,
/// the child is killed; on Unix every process it started is killed when the run ends, however it
/// ends. An empty `command` is refused, and so is a run `stop` ended before it started.
pub fn run_child(
    command: &[String],
    envs: &[(&str, OsString)],
    limit: Duration,
    stderr: Stderr,
    stop: &Stop,
) -> io::Result<Ran> {
    run_child_capped(command, envs, limit, stderr, stop, OUTPUT_CAP_BYTES)
}

/// `run_child` with the output cap as an argument, so a test can reach it without 64 MiB.
pub fn run_child_capped(
    command: &[String],
    envs: &[(&str, OsString)],
    limit: Duration,
    stderr: Stderr,
    stop: &Stop,
    cap: usize,
) -> io::Result<Ran> {
    let Some((program, args)) = command.split_first() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "no command to run",
        ));
    };
    let mut run = Command::new(program);
    run.args(args)
        .env_clear()
        .envs(envs.iter().map(|(key, value)| (key, value)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(match stderr {
            Stderr::Drop => Stdio::null(),
            Stderr::Inherit => Stdio::inherit(),
        });
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut run, 0);
    let mut running = stop.lock();
    if matches!(*running, Running::Over) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "stopped before it started",
        ));
    }
    // Made under the lock, so a stop finds either no folder yet or the child that owns it.
    let folder = tempfile::TempDir::new()?;
    run.current_dir(folder.path());
    let mut child = spawn_alone(&mut run)?;
    let deadline = Instant::now() + limit;
    let out = child.stdout.take().expect("standard output is piped");
    *running = Running::Child(child, folder);
    drop(running);
    let (sent, read) = mpsc::channel();
    let reader = thread::Builder::new().spawn(move || {
        let mut bytes = Vec::new();
        let _ = sent.send(
            out.take(cap as u64 + 1)
                .read_to_end(&mut bytes)
                .map(|_| bytes),
        );
    });
    let ran = reader.and_then(|_| match read.recv_timeout(limit) {
        Ok(read) => read.and_then(|stdout| {
            if stdout.len() > cap {
                return Ok((Ended::TooMuchOutput, Vec::new()));
            }
            loop {
                let status = match &mut *stop.lock() {
                    Running::Child(child, _) => child.try_wait()?,
                    // A stop took the child and killed it.
                    Running::Over => return Ok((Ended::Signal, Vec::new())),
                    Running::NotYet => {
                        unreachable!("only a stop takes the child, and it ends the run")
                    }
                };
                if let Some(status) = status {
                    return Ok((status.code().map_or(Ended::Signal, Ended::Exit), stdout));
                }
                if Instant::now() >= deadline {
                    return Ok((Ended::TimedOut, Vec::new()));
                }
                thread::sleep(Duration::from_millis(10));
            }
        }),
        Err(RecvTimeoutError::Timeout) => Ok((Ended::TimedOut, Vec::new())),
        // Only a panic ends the reader unsent, and no test can make one without a seam for it.
        Err(RecvTimeoutError::Disconnected) => {
            Err(io::Error::other("the output reader ended without a word"))
        }
    });
    // Every run ends with its group killed, so nothing it started outlives it.
    stop.now();
    let (ended, stdout) = ran?;
    Ok(Ran { ended, stdout })
}

/// Starts `command` while no other `spawn_alone` starts one. Off Linux a pipe is made open to
/// every child and only then closed to them, so a child starting on another thread could hold
/// this one's pipes open for as long as it runs: a source's output past its time limit, or the
/// answer of a window until a source ends.
pub fn spawn_alone(command: &mut Command) -> io::Result<Child> {
    static SPAWN: Mutex<()> = Mutex::new(());
    let _starting = SPAWN.lock().unwrap_or_else(PoisonError::into_inner);
    command.spawn()
}

/// Kills `child`, with its process group on Unix, reaps it, and only then removes its working
/// `folder`, so no process of the group is still writing there.
fn kill(mut child: Child, folder: tempfile::TempDir) {
    #[cfg(unix)]
    if let Err(e) = kill_group(&mut child) {
        // Only a process of another user refuses it, and no test can start one.
        eprintln!("brain could not kill what a run started: {e}");
    }
    #[cfg(not(unix))]
    let _ = child.kill();
    let _ = child.wait();
    drop(folder);
}

/// Kills the process group `child` leads. A group already gone has nothing left to kill.
#[cfg(unix)]
fn kill_group(child: &mut Child) -> io::Result<()> {
    use rustix::io::Errno;
    use rustix::process::{Pid, Signal, kill_process_group};
    let group = Pid::from_child(child);
    let killed = || match kill_process_group(group, Signal::KILL) {
        Ok(()) | Err(Errno::SRCH) => Ok(()),
        Err(e) => Err(e),
    };
    // macOS refuses a group whose one process has ended unreaped, so it is reaped and tried
    // again. A failed reap stops nothing: the retry says how the group stands.
    match killed() {
        Err(Errno::PERM) => {
            let _ = child.try_wait();
            killed()
        }
        done => done,
    }
    .map_err(io::Error::from)
}

/// The folders a child looks in for the system's own programs, and Homebrew's.
#[cfg(unix)]
pub fn system_path() -> OsString {
    "/usr/local/bin:/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin".into()
}

/// `%SystemRoot%\System32;%SystemRoot%`, expanded: a child's search path is not.
#[cfg(not(unix))]
pub fn system_path() -> OsString {
    let root = system_root();
    let mut path = root.clone();
    path.push(r"\System32;");
    path.push(root);
    path
}

#[cfg(not(unix))]
fn system_root() -> OsString {
    std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())
}

/// What a child needs to run as the person whose home folder is `home`: `HOME` and
/// `system_path`.
#[cfg(unix)]
pub fn system_env(home: &Path) -> Vec<(&'static str, OsString)> {
    vec![("HOME", home.into()), ("PATH", system_path())]
}

/// `HOME` and `system_path`, with `SystemRoot`, without which CPython and Winsock fail, and
/// `USERPROFILE`, where Windows programs look for the home folder.
#[cfg(not(unix))]
pub fn system_env(home: &Path) -> Vec<(&'static str, OsString)> {
    vec![
        ("HOME", home.into()),
        ("PATH", system_path()),
        ("SystemRoot", system_root()),
        ("USERPROFILE", home.into()),
    ]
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

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_child_runs_with_home_and_the_system_path_only() {
        let env = system_env(Path::new("/home/someone"));
        assert_eq!(
            env,
            [
                ("HOME", OsString::from("/home/someone")),
                ("PATH", system_path()),
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_group_whose_leader_has_ended_unreaped_is_killed_without_error() {
        use rustix::process::{Pid, WaitId, WaitIdOptions, waitid};
        let mut ends = Command::new("/usr/bin/true");
        std::os::unix::process::CommandExt::process_group(&mut ends, 0);
        let mut child = spawn_alone(&mut ends).unwrap();
        let pid = Pid::from_child(&child);
        waitid(
            WaitId::Pid(pid),
            WaitIdOptions::EXITED | WaitIdOptions::NOWAIT,
        )
        .unwrap();
        assert_eq!(kill_group(&mut child).map_err(|e| e.raw_os_error()), Ok(()));
        child.wait().unwrap();
        assert_eq!(kill_group(&mut child).map_err(|e| e.raw_os_error()), Ok(()));
    }

    #[cfg(unix)]
    #[test]
    fn a_group_whose_leader_was_reaped_elsewhere_is_still_killed() {
        use rustix::process::{Pid, WaitId, WaitIdOptions, waitid};
        let mut run = Command::new("/bin/sh");
        run.args(["-c", "sleep 300 &"]).stdout(Stdio::piped());
        std::os::unix::process::CommandExt::process_group(&mut run, 0);
        let mut child = spawn_alone(&mut run).unwrap();
        let mut out = child.stdout.take().unwrap();
        // Reaped behind std's back, so its own wait on the child fails.
        waitid(WaitId::Pid(Pid::from_child(&child)), WaitIdOptions::EXITED).unwrap();
        assert!(child.try_wait().is_err());
        let (sent, closed) = mpsc::channel();
        thread::spawn(move || sent.send(out.read_to_end(&mut Vec::new()).is_ok()));
        assert_eq!(kill_group(&mut child).map_err(|e| e.raw_os_error()), Ok(()));
        // The sleep holds the pipe until it dies: killed, at once; spared, for 300 s.
        assert_eq!(closed.recv_timeout(Duration::from_secs(60)), Ok(true));
    }

    #[cfg(not(unix))]
    #[test]
    fn a_windows_child_also_gets_the_system_root_and_its_profile() {
        let home = Path::new(r"C:\Users\someone");
        let env = system_env(home);
        let names: Vec<&str> = env.iter().map(|(name, _)| *name).collect();
        assert_eq!(names, ["HOME", "PATH", "SystemRoot", "USERPROFILE"]);
        assert_eq!(env[3].1, OsString::from(home));
        assert_eq!(env[2].1, system_root());
    }
}
