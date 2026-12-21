//! Handing this process over to another program, and whether whoever reads it is still there.

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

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
        Parent(sys::Parent::now())
    }

    /// Whether the process `now` found has gone. Unix hands a process its parent's children when
    /// it dies, so the parent id changes; Windows keeps the id, so the parent itself is held open
    /// and asked whether it has ended.
    pub fn gone(&self) -> bool {
        self.0.gone()
    }
}

/// How often a helper looks for its parent: a syscall each time, so cheap, and seldom enough to
/// cost nothing while it waits.
pub const PARENT_EVERY: Duration = Duration::from_secs(2);

/// Ends this process with code 0 once the process that started it has gone, looked at every
/// `every` on a thread of its own, after running `last`. An AI app that quits or is killed does not
/// always close what its helpers read, so a helper that waits only for its input to end can wait
/// for ever.
pub fn end_with_parent(every: Duration, last: impl FnOnce() + Send + 'static) -> io::Result<()> {
    let parent = Parent::now();
    std::thread::Builder::new()
        .name("parent".into())
        .spawn(move || {
            while !parent.gone() {
                std::thread::sleep(every);
            }
            last();
            std::process::exit(0)
        })
        .map(drop)
}

#[cfg(unix)]
mod sys {
    pub struct Parent(i32);

    impl Parent {
        pub fn now() -> Parent {
            Parent(id())
        }

        pub fn gone(&self) -> bool {
            id() != self.0
        }
    }

    fn id() -> i32 {
        rustix::process::getppid().map_or(0, |p| p.as_raw_nonzero().get())
    }
}

#[cfg(windows)]
mod sys {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

    use windows_sys::Win32::Foundation::{
        ERROR_INVALID_PARAMETER, FILETIME, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
        WAIT_OBJECT_0,
    };
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentProcessId, GetProcessTimes, OpenProcess,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };

    /// The parent held open, so its id cannot pass to another process while it is asked about.
    pub enum Parent {
        Held(OwnedHandle),
        /// Gone before it could be held.
        Gone,
        /// Not found or not ours to open: never said gone.
        Unknown,
    }

    impl Parent {
        pub fn now() -> Parent {
            let Some(id) = parent_id() else {
                return Parent::Unknown;
            };
            // SAFETY: plain call; a null handle is a failure, checked below.
            let raw = unsafe {
                OpenProcess(
                    PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                    0,
                    id,
                )
            };
            if raw.is_null() {
                // SAFETY: plain call, right after the one that failed.
                return match unsafe { GetLastError() } {
                    ERROR_INVALID_PARAMETER => Parent::Gone,
                    _ => Parent::Unknown,
                };
            }
            // SAFETY: `raw` is a process handle just opened and owned by nothing else.
            let held = unsafe { OwnedHandle::from_raw_handle(raw) };
            // An id taken by a process started after this one is not the parent: it has gone.
            // SAFETY: the pseudo handle of this process needs no closing.
            match (started(raw), started(unsafe { GetCurrentProcess() })) {
                (Some(theirs), Some(ours)) if theirs > ours => Parent::Gone,
                _ => Parent::Held(held),
            }
        }

        pub fn gone(&self) -> bool {
            match self {
                // SAFETY: the handle is open for as long as `self` holds it.
                Parent::Held(h) => unsafe {
                    WaitForSingleObject(h.as_raw_handle(), 0) == WAIT_OBJECT_0
                },
                Parent::Gone => true,
                Parent::Unknown => false,
            }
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

    /// This process's parent id, from a list of every process.
    fn parent_id() -> Option<u32> {
        // SAFETY: plain call; failure is INVALID_HANDLE_VALUE, checked below.
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snapshot == INVALID_HANDLE_VALUE {
            return None;
        }
        // SAFETY: `snapshot` was just opened and is owned by nothing else.
        let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
        // SAFETY: plain call.
        let me = unsafe { GetCurrentProcessId() };
        // SAFETY: an all-zero PROCESSENTRY32W is a valid value of plain integers.
        let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        // SAFETY: `snapshot` is open and `entry` is sized as the call asks.
        let mut more = unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut entry) } != 0;
        while more {
            if entry.th32ProcessID == me {
                return Some(entry.th32ParentProcessID);
            }
            // SAFETY: as above.
            more = unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) } != 0;
        }
        None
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
