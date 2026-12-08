//! Handing this process over to another program, running a child to its end, and whether whoever
//! reads this process is still there.

use std::ffi::OsString;
use std::io::{self, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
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
        match command.status() {
            Ok(status) => std::process::exit(status.code().unwrap_or(1)),
            Err(e) => e,
        }
    }
}

/// A request that this process end: SIGTERM on Unix, which `brain stop` sends through launchd.
/// While a `Hold` lasts, a request only marks itself `asked`, so the holder can stop what it
/// started; at any other time, and once a hold ends after one came, the process ends as the
/// request would end it.
pub struct EndRequest {
    asked: Arc<AtomicBool>,
    at_once: Arc<AtomicBool>,
}

/// Defers an `EndRequest` while it lives.
pub struct Hold<'a>(&'a EndRequest);

impl EndRequest {
    /// Windows sends no SIGTERM: a stopped program there is ended outright.
    pub fn listen() -> io::Result<EndRequest> {
        let request = EndRequest {
            asked: Arc::new(AtomicBool::new(false)),
            at_once: Arc::new(AtomicBool::new(true)),
        };
        #[cfg(unix)]
        {
            use signal_hook::consts::SIGTERM;
            signal_hook::flag::register_conditional_default(SIGTERM, request.at_once.clone())?;
            signal_hook::flag::register(SIGTERM, request.asked.clone())?;
        }
        Ok(request)
    }

    pub fn asked(&self) -> bool {
        self.asked.load(Ordering::SeqCst)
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
            signal_hook::low_level::emulate_default_handler(signal_hook::consts::SIGTERM)
                .expect("SIGTERM has a default action");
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
/// killed, and one not started yet is refused. Once the run is over it does nothing.
#[derive(Clone, Default)]
pub struct Stop(Arc<Mutex<Running>>);

#[derive(Default)]
enum Running {
    #[default]
    NotYet,
    Child(Child),
    Over,
}

impl Stop {
    pub fn now(&self) {
        let mut running = self.lock();
        match &mut *running {
            Running::NotYet => *running = Running::Over,
            Running::Child(child) => kill(child),
            Running::Over => {}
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
    let folder = tempfile::TempDir::new()?;
    let mut run = Command::new(program);
    run.args(args)
        .env_clear()
        .envs(envs.iter().map(|(key, value)| (key, value)))
        .current_dir(folder.path())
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
    let mut child = run.spawn()?;
    let deadline = Instant::now() + limit;
    let out = child.stdout.take().expect("standard output is piped");
    *running = Running::Child(child);
    drop(running);
    let (sent, read) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = sent.send(
            out.take(cap as u64 + 1)
                .read_to_end(&mut bytes)
                .map(|_| bytes),
        );
    });
    let ran = match read.recv_timeout(limit) {
        Ok(read) => read.and_then(|stdout| {
            if stdout.len() > cap {
                return Ok((Ended::TooMuchOutput, Vec::new()));
            }
            loop {
                let status = match &mut *stop.lock() {
                    Running::Child(child) => child.try_wait()?,
                    _ => unreachable!("only the run itself lets go of its child"),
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
        Err(_) => Ok((Ended::TimedOut, Vec::new())),
    };
    // Every run ends with its group killed, so nothing it started outlives it.
    if let Running::Child(mut child) = std::mem::replace(&mut *stop.lock(), Running::Over) {
        kill(&mut child);
    }
    let (ended, stdout) = ran?;
    Ok(Ran { ended, stdout })
}

/// Kills `child`, with its process group on Unix, and reaps it.
fn kill(child: &mut Child) {
    #[cfg(unix)]
    let _ = rustix::process::kill_process_group(
        rustix::process::Pid::from_child(child),
        rustix::process::Signal::KILL,
    );
    #[cfg(not(unix))]
    let _ = child.kill();
    let _ = child.wait();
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
