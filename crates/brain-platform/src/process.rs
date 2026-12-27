//! Handing this process over to another program, and whether whoever reads it is still there.

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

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

/// `replace`, for a helper that ends with whoever started it. Outside Unix this process waits as
/// `program`'s parent, so the helper would watch it in place of whoever started this one: it ends
/// when that has gone, as `program` would, and the helper, watching it, ends then too.
/// The watch is dropped before this process exits with `program`'s code, so a parent going as
/// `program` ends cannot make that code 0.
pub fn replace_ending_with_parent(program: &Path, args: &[OsString]) -> io::Error {
    #[cfg(unix)]
    {
        replace(program, args)
    }
    #[cfg(not(unix))]
    {
        let watch = match end_with_parent(PARENT_EVERY, || {}) {
            Ok(watch) => watch,
            Err(e) => return e,
        };
        match Command::new(program).args(args).status() {
            Ok(status) => {
                drop(watch);
                std::process::exit(status.code().unwrap_or(1))
            }
            Err(e) => e,
        }
    }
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

/// The process that started this one, as it was when `Parent::now` asked.
pub struct Parent(sys::Parent);

impl Parent {
    /// The process that started this one, to ask later whether it has gone.
    pub fn now() -> Parent {
        Parent(sys::Parent::now(false))
    }

    /// The process that started this one and the one that started it, gone when either is. An app
    /// that starts a helper through a shell (`sh -c`) is the helper's grandparent, and the shell,
    /// waiting on the helper, outlives the app. On Windows the parent alone: an app's own parent
    /// there is often a launcher that ends while the app runs, and no shell between an app and a
    /// helper has been seen there.
    pub fn with_grandparent() -> Parent {
        Parent(sys::Parent::now(true))
    }

    /// Whether a process `now` found has gone. Unix hands a process its parent's children when it
    /// dies, so the parent id changes, and the grandparent's going changes the parent's own parent
    /// id; Windows keeps the ids, so the parent is held open and asked whether it has ended. One
    /// already gone when `now` looked is never said gone, as on Unix, where this process was
    /// handed on before it could look.
    pub fn gone(&self) -> bool {
        let gone = self.0.gone();
        if !gone {
            crate::fs::test_step(format_args!("parent there"));
        }
        gone
    }
}

/// How often a helper looks for its parent: a syscall each time, so cheap, and seldom enough to
/// cost nothing while it waits.
pub const PARENT_EVERY: Duration = Duration::from_secs(2);

/// Ends this process with code 0 once the process that started it has gone, looked at every
/// `every` on a thread of its own, after running `last`, for as long as the `Watch` it gives is
/// held. An AI app that quits or is killed does not always close what its helpers read, so a
/// helper that waits only for its input to end can wait for ever.
pub fn end_with_parent(every: Duration, last: impl FnOnce() + Send + 'static) -> io::Result<Watch> {
    let parent = Parent::now();
    end_when(move || parent.gone(), every, last)
}

/// `end_with_parent`, ending also when the parent's own parent has gone: for a helper an app
/// starts through a shell.
pub fn end_with_grandparent(
    every: Duration,
    last: impl FnOnce() + Send + 'static,
) -> io::Result<Watch> {
    let parent = Parent::with_grandparent();
    end_when(move || parent.gone(), every, last)
}

/// A watch on the parent, which ends this process only while it is held. A helper drops it before
/// it ends the usual way, so the watch cannot exit under that end: once the drop returns, it never
/// will. One already ending the process finishes first, and the drop does not return.
#[must_use = "the watch stops when this is dropped"]
pub struct Watch(Arc<Stop>);

/// Whether a watch has stopped, and what wakes its thread to see it at once.
#[derive(Default)]
struct Stop {
    stopped: Mutex<bool>,
    changed: Condvar,
}

impl Drop for Watch {
    fn drop(&mut self) {
        *self
            .0
            .stopped
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = true;
        self.0.changed.notify_all();
        crate::fs::test_step(format_args!("parent no longer watched"));
    }
}

/// `end_with_parent`, ending once `gone` says so.
fn end_when(
    gone: impl Fn() -> bool + Send + 'static,
    every: Duration,
    last: impl FnOnce() + Send + 'static,
) -> io::Result<Watch> {
    let stop = Arc::new(Stop::default());
    let watching = stop.clone();
    std::thread::Builder::new()
        .name("parent".into())
        .spawn(move || {
            // Held except while it waits, and until the exit, so a drop of the watch waits for an
            // end begun.
            let mut stopped = watching
                .stopped
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            loop {
                if *stopped {
                    return;
                }
                if gone() {
                    last();
                    std::process::exit(0)
                }
                // Woken by a drop, so the thread, and on Windows the parent it holds open, goes
                // with the watch.
                stopped = watching
                    .changed
                    .wait_timeout_while(stopped, every, |stopped| !*stopped)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
        })?;
    Ok(Watch(stop))
}

#[cfg(unix)]
mod sys {
    pub struct Parent {
        parent: i32,
        /// The parent's parent when it was asked for.
        grand: Option<i32>,
    }

    impl Parent {
        pub fn now(grand: bool) -> Parent {
            let parent = id();
            let grand = if grand { parent_of(parent) } else { None };
            Parent { parent, grand }
        }

        pub fn gone(&self) -> bool {
            id() != self.parent
                || self
                    .grand
                    .is_some_and(|g| parent_of(self.parent).is_some_and(|now| now != g))
        }
    }

    fn id() -> i32 {
        rustix::process::getppid().map_or(0, |p| p.as_raw_nonzero().get())
    }

    /// The parent id of another process, or None when it cannot be read.
    #[cfg(target_os = "linux")]
    fn parent_of(pid: i32) -> Option<i32> {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // `pid (name) state ppid ...`, where the name may hold spaces and brackets.
        let (_, rest) = stat.rsplit_once(')')?;
        rest.split_whitespace().nth(1)?.parse().ok()
    }

    #[cfg(target_os = "macos")]
    fn parent_of(pid: i32) -> Option<i32> {
        // SAFETY: an all-zero proc_bsdinfo is a valid value of plain integers and bytes.
        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
        // SAFETY: `info` is a valid buffer of `size` bytes for this flavour.
        let got = unsafe {
            libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size)
        };
        (got == size).then_some(info.pbi_ppid as i32)
    }

    /// Elsewhere the grandparent is never said gone, so only the parent ends a helper.
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    fn parent_of(_: i32) -> Option<i32> {
        None
    }
}

#[cfg(windows)]
mod sys {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

    use windows_sys::Win32::Foundation::{FILETIME, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentProcessId, GetProcessTimes, OpenProcess,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };

    /// The parent, held open so its id cannot pass to another process while it is asked about.
    /// None when it could not be held, which is never said gone.
    pub struct Parent(Option<OwnedHandle>);

    impl Parent {
        /// The grandparent is not watched here (see `Parent::with_grandparent`).
        pub fn now(_grand: bool) -> Parent {
            // SAFETY: plain call.
            let me = unsafe { GetCurrentProcessId() };
            // SAFETY: the pseudo handle of this process needs no closing.
            Parent(parent_of(me).and_then(|id| hold(id, unsafe { GetCurrentProcess() })))
        }

        pub fn gone(&self) -> bool {
            // SAFETY: the handle is open for as long as `self` holds it.
            self.0.as_ref().is_some_and(|h| unsafe {
                WaitForSingleObject(h.as_raw_handle(), 0) == WAIT_OBJECT_0
            })
        }
    }

    /// Holds the process `id`, the parent of the process behind `child`, or None when it has gone
    /// already, ended or with its id taken since, or is not ours to open, as the idle process,
    /// id 0, is not.
    fn hold(id: u32, child: HANDLE) -> Option<OwnedHandle> {
        // SAFETY: plain call; a null handle is a failure, checked below.
        let raw = unsafe {
            OpenProcess(
                PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                0,
                id,
            )
        };
        if raw.is_null() {
            return None;
        }
        // SAFETY: `raw` is a process handle just opened and owned by nothing else.
        let held = unsafe { OwnedHandle::from_raw_handle(raw) };
        // An ended process can still be opened while anything holds a handle to it, such as the
        // process that started it.
        // SAFETY: `raw` is open, held by `held`.
        if unsafe { WaitForSingleObject(raw, 0) } == WAIT_OBJECT_0 {
            return None;
        }
        // An id taken by a process started after the child is not its parent, which has gone.
        // The times are the wall clock's, so one set back between the two starts can make a
        // parent look later: that parent is not watched, which never ends a helper early. Nor is
        // one whose start, or the child's, cannot be read.
        match (started(raw), started(child)) {
            (Some(theirs), Some(child)) if theirs <= child => Some(held),
            _ => None,
        }
    }

    /// When the process behind `h` started, in Windows' own ticks.
    fn started(h: HANDLE) -> Option<u64> {
        let zero = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let (mut made, mut ended, mut kernel, mut user) = (zero, zero, zero, zero);
        // SAFETY: `h` is a process handle and each out pointer is a valid FILETIME.
        let ok = unsafe { GetProcessTimes(h, &mut made, &mut ended, &mut kernel, &mut user) };
        (ok != 0).then(|| (u64::from(made.dwHighDateTime) << 32) | u64::from(made.dwLowDateTime))
    }

    /// The parent id of the process `id`, from a list of every process. Windows keeps the id
    /// after the parent ends, so `hold` checks it.
    fn parent_of(id: u32) -> Option<u32> {
        // SAFETY: plain call; failure is INVALID_HANDLE_VALUE, checked below.
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snapshot == INVALID_HANDLE_VALUE {
            return None;
        }
        // SAFETY: `snapshot` was just opened and is owned by nothing else.
        let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
        // SAFETY: an all-zero PROCESSENTRY32W is a valid value of plain integers.
        let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        // SAFETY: `snapshot` is open and `entry` is sized as the call asks.
        let mut more = unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut entry) } != 0;
        while more {
            if entry.th32ProcessID == id {
                return Some(entry.th32ParentProcessID);
            }
            // SAFETY: as above.
            more = unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) } != 0;
        }
        None
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// A process started after the one asking cannot be its parent: its id was taken since.
        #[test]
        fn a_parent_that_looks_newer_than_its_child_is_not_watched() {
            // SAFETY: the pseudo handle of this process needs no closing.
            let me = unsafe { GetCurrentProcess() };
            // The clock ticks about every 16 ms, so two starts can read the same: one that reads
            // later than this process's is what the test is about.
            let mut newer = loop {
                let mut newer = lasting();
                if started(newer.as_raw_handle()) > started(me) {
                    break newer;
                }
                let _ = newer.kill();
                let _ = newer.wait();
            };
            let held = hold(newer.id(), me);
            let _ = newer.kill();
            let _ = newer.wait();
            assert!(held.is_none());
        }

        /// A parent that has ended is gone already, though its id still opens while the process
        /// that started it holds it, as this test does by keeping `ended`.
        #[test]
        fn an_ended_parent_still_held_is_not_watched() {
            let mut ended = std::process::Command::new("cmd")
                .args(["/d", "/c", "exit", "0"])
                .spawn()
                .unwrap();
            ended.wait().unwrap();
            let mut later = lasting();
            let held = hold(ended.id(), later.as_raw_handle());
            let _ = later.kill();
            let _ = later.wait();
            assert!(held.is_none());
        }

        /// A parent is not watched when the child's start cannot be read, so it cannot be told
        /// from a process that took a gone parent's id.
        #[test]
        fn a_parent_is_not_watched_when_the_childs_start_cannot_be_read() {
            // SAFETY: plain calls; this process is there to be opened.
            let me = unsafe { GetCurrentProcessId() };
            let parent = parent_of(me).expect("this process has a parent");
            // Watched, so the child's start is all that keeps it from being watched below.
            // SAFETY: the pseudo handle of this process needs no closing.
            assert!(hold(parent, unsafe { GetCurrentProcess() }).is_some());
            // SAFETY: as above; the handle, opened to wait on alone, cannot be asked its times.
            let raw = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, me) };
            assert!(!raw.is_null());
            // SAFETY: `raw` was just opened and is owned by nothing else.
            let child = unsafe { OwnedHandle::from_raw_handle(raw) };
            assert!(started(child.as_raw_handle()).is_none());
            assert!(hold(parent, child.as_raw_handle()).is_none());
        }

        /// A process that runs for up to an hour, longer than any test, alone: killing it leaves
        /// nothing running.
        fn lasting() -> std::process::Child {
            std::process::Command::new("ping")
                .args(["-n", "3600", "127.0.0.1"])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap()
        }
    }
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
mod watch_tests {
    use super::*;

    /// A watch's thread goes when the watch is dropped, not at its next look: on Windows it holds
    /// the parent open while it runs.
    #[test]
    fn a_dropped_watch_ends_its_thread_at_once() {
        let (alive, ended) = std::sync::mpsc::channel::<()>();
        let (looked, looks) = std::sync::mpsc::channel();
        let there = move || {
            let _ = looked.send(());
            false
        };
        // `alive` is dropped with the thread, which owns it until it ends. The next look is an hour
        // off, so only the drop of the watch can end the thread while this test runs.
        let watch = end_when(there, Duration::from_secs(3600), move || drop(alive)).unwrap();
        // The thread lets go of what the drop below takes only in the wait after this look.
        looks.recv().unwrap();
        drop(watch);
        // Reached only by a thread that waits on for its next look.
        let stuck = Duration::from_secs(90);
        assert_eq!(
            ended.recv_timeout(stuck),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        );
    }
}
