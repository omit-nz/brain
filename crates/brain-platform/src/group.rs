//! Process groups: a program started in a group of its own, waited on until a time or a stop
//! flag, and stopped with everything it started. Unix only; elsewhere each start says so.

use std::ffi::OsStr;
use std::io::{self, PipeReader};
use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// How a wait on a group ended.
#[derive(Debug)]
pub enum Ended {
    /// The leader exited, with its code; `None` when a signal ended it.
    Exited(Option<i32>),
    TimedOut,
    /// The stop flag was set.
    Stopped,
}

/// A program running in a process group it leads, its output and errors on one pipe.
#[derive(Debug)]
pub struct Group {
    child: Child,
    output: Option<PipeReader>,
}

impl Group {
    /// Starts `command` leading a group of its own, stdin empty, stdout and stderr one pipe.
    /// `command` is taken whole, so the pipe's writing ends it holds close once it has started.
    #[cfg(unix)]
    pub fn start(mut command: Command) -> io::Result<Group> {
        use std::os::unix::process::CommandExt;
        // The pipe is made under the spawn lock too: off Linux it is open to every child until
        // it is closed to them.
        let (child, reader) = crate::process::alone(|| {
            let (reader, writer) = io::pipe()?;
            command
                .process_group(0)
                .stdin(std::process::Stdio::null())
                .stdout(writer.try_clone()?)
                .stderr(writer);
            Ok((command.spawn()?, reader))
        })?;
        Ok(Group {
            child,
            output: Some(reader),
        })
    }

    #[cfg(not(unix))]
    pub fn start(_: Command) -> io::Result<Group> {
        Err(unsupported())
    }

    /// The leader's process id, which is the group's.
    pub fn id(&self) -> i32 {
        self.child.id() as i32
    }

    /// The merged output; `None` once taken.
    pub fn output(&mut self) -> Option<PipeReader> {
        self.output.take()
    }

    /// Waits for the leader to exit, `until` to pass or `stop` to be set, whichever comes first.
    pub fn wait(&mut self, until: Instant, stop: &AtomicBool) -> io::Result<Ended> {
        loop {
            if let Some(status) = self.child.try_wait()? {
                return Ok(Ended::Exited(status.code()));
            }
            if stop.load(Ordering::SeqCst) {
                return Ok(Ended::Stopped);
            }
            let now = Instant::now();
            if now >= until {
                return Ok(Ended::TimedOut);
            }
            std::thread::sleep((until - now).min(Duration::from_millis(100)));
        }
    }

    /// Stops the group as `stop_group` does, then reaps the leader. A leader that has exited is
    /// reaped before every signal, so it never stands as a member that has ended.
    pub fn stop(&mut self, grace: Duration) -> io::Result<()> {
        let pgid = self.id();
        let child = &mut self.child;
        stop_pgid(pgid, grace, &mut || {
            let _ = child.try_wait();
        })?;
        self.child.wait()?;
        Ok(())
    }
}

/// Starts `command` leading a group of its own, with stdin, stdout and stderr empty, and reaps it
/// on a thread of its own when it ends.
#[cfg(unix)]
pub fn detach(command: &mut Command) -> io::Result<()> {
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;
    command
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = crate::process::spawn_alone(command)?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(not(unix))]
pub fn detach(_: &mut Command) -> io::Result<()> {
    Err(unsupported())
}

/// Sets `flag` when this process is asked to end (SIGTERM or SIGINT).
#[cfg(unix)]
pub fn on_term(flag: Arc<AtomicBool>) -> io::Result<()> {
    use signal_hook::consts::{SIGINT, SIGTERM};
    signal_hook::flag::register(SIGTERM, flag.clone())?;
    signal_hook::flag::register(SIGINT, flag)?;
    Ok(())
}

#[cfg(not(unix))]
pub fn on_term(_: Arc<AtomicBool>) -> io::Result<()> {
    Err(unsupported())
}

/// The program `program` names, canonical: an absolute path as it is, a bare name from the first
/// absolute folder on `path` holding an executable file of that name. A relative path with a
/// folder in it would be read from wherever the program runs, so it is refused.
#[cfg(unix)]
pub fn resolve(program: &str, path: &OsStr) -> io::Result<PathBuf> {
    use std::path::Path;
    let executable = |at: &Path| -> Option<PathBuf> {
        let real = at.canonicalize().ok()?;
        let runs = rustix::fs::access(&real, rustix::fs::Access::EXEC_OK).is_ok();
        (std::fs::metadata(&real).ok()?.is_file() && runs).then_some(real)
    };
    let named = Path::new(program);
    let found = if named.is_absolute() {
        executable(named)
    } else if named.components().count() > 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{program} is a relative path: give a bare name or an absolute path"),
        ));
    } else {
        std::env::split_paths(path)
            .filter(|dir| dir.is_absolute())
            .find_map(|dir| executable(&dir.join(named)))
    };
    found.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("{program} is not a program brain can find"),
        )
    })
}

#[cfg(not(unix))]
pub fn resolve(_: &str, _: &OsStr) -> io::Result<PathBuf> {
    Err(unsupported())
}

/// Stops the process group `pgid`: SIGTERM, then SIGKILL once `grace` has passed if any member is
/// left. A group with no member left is stopped. An id below 2 names no one group (1 is every
/// process this user may signal), so it is refused.
pub fn stop_group(pgid: i32, grace: Duration) -> io::Result<()> {
    stop_pgid(pgid, grace, &mut || {})
}

/// `stop_group`, with `reap` called before every signal, so a leader that is this process's child
/// and has ended is gone from the group rather than standing in it unreaped.
#[cfg(unix)]
fn stop_pgid(pgid: i32, grace: Duration, reap: &mut dyn FnMut()) -> io::Result<()> {
    use rustix::io::Errno;
    use rustix::process::{Pid, Signal, kill_process_group, test_kill_process_group};
    let group = (pgid > 1)
        .then(|| Pid::from_raw(pgid))
        .flatten()
        .ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, format!("{pgid} is no group"))
        })?;
    // Whether a member is there. macOS refuses a group whose members have all ended unreaped by
    // their parents: they are there until reaped, and a SIGKILL refused that way has nothing left
    // to kill.
    let mut there = |send: &dyn Fn() -> rustix::io::Result<()>| {
        reap();
        match send() {
            Ok(()) | Err(Errno::PERM) => Ok(true),
            Err(Errno::SRCH) => Ok(false),
            Err(e) => Err(io::Error::from(e)),
        }
    };
    if !there(&|| kill_process_group(group, Signal::TERM))? {
        return Ok(());
    }
    let end = Instant::now() + grace;
    while Instant::now() < end {
        if !there(&|| test_kill_process_group(group))? {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    there(&|| kill_process_group(group, Signal::KILL))?;
    Ok(())
}

#[cfg(not(unix))]
fn stop_pgid(_: i32, _: Duration, _: &mut dyn FnMut()) -> io::Result<()> {
    Err(unsupported())
}

/// When process `pid` started, as `ps` prints it in the C locale and UTC, so neither a locale nor a
/// time zone changed between two reads makes one process look like two; `None` when there is no
/// such process. Compared only for equality, so a pid the system reused reads as another process.
#[cfg(unix)]
pub fn start_time(pid: i32) -> io::Result<Option<String>> {
    use std::process::Stdio;
    let mut ps = Command::new("/bin/ps");
    ps.args(["-o", "lstart=", "-p", &pid.to_string()])
        .env("LC_ALL", "C")
        .env("TZ", "UTC0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let out = crate::process::spawn_alone(&mut ps)?.wait_with_output()?;
    let said = String::from_utf8_lossy(&out.stdout).trim().to_string();
    match out.status.code() {
        Some(0) if !said.is_empty() => Ok(Some(said)),
        // `ps` says no such process by printing nothing and exiting 1.
        Some(1) if said.is_empty() => Ok(None),
        _ => Err(io::Error::other(format!(
            "ps -p {pid} failed: {}",
            out.status
        ))),
    }
}

#[cfg(not(unix))]
pub fn start_time(_: i32) -> io::Result<Option<String>> {
    Err(unsupported())
}

#[cfg(not(unix))]
fn unsupported() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "process groups are not supported here",
    )
}
