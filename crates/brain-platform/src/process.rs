//! Handing this process over to another program, and whether whoever reads it is still there.

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

#[cfg(windows)]
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::{INVALID_HANDLE_VALUE, WAIT_OBJECT_0},
    System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    },
    System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject,
    },
};

#[cfg(windows)]
use crate::screen::windows::front::exe;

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

/// Runs `end`, then ends each process of the program `program` that ran before it, of those `host`
/// started where one is named, and returns once none is left. One of the same name that runs from
/// outside the folder `program`'s install is in is another brain's, and is left. Only a Windows
/// task leaves processes behind its end, so elsewhere this is `end` alone.
#[cfg_attr(not(windows), allow(unused_variables))]
pub(crate) fn end_with(
    program: &Path,
    host: Option<&str>,
    within: Duration,
    end: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    // Held before `end`, while the host is still there to show which are its own.
    #[cfg(windows)]
    let found = processes_of(program, host);
    end()?;
    #[cfg(windows)]
    {
        // Said only now: the task is asked to end even when what it leaves cannot be found.
        let found = found?;
        // All are ended before any is waited for, so that one that stays keeps no other running.
        for process in found.iter().flatten() {
            // SAFETY: the handle is open. One that has exited already refuses, the wait answers.
            unsafe { TerminateProcess(process.as_raw_handle(), 1) };
        }
        for process in found {
            let process = process?;
            let within = within.as_millis() as u32;
            // SAFETY: the handle is open.
            if unsafe { WaitForSingleObject(process.as_raw_handle(), within) } != WAIT_OBJECT_0 {
                let program = program.display();
                return Err(io::Error::other(format!("{program} did not exit")));
            }
        }
    }
    Ok(())
}

/// A handle on each process `end_with` is to end, or why there is none. While one is held, its id
/// names no other process.
#[cfg(windows)]
fn processes_of(program: &Path, host: Option<&str>) -> io::Result<Vec<io::Result<OwnedHandle>>> {
    // The folder of `brain-current`, where an update also sets aside the brain it runs.
    let root = program.parent().and_then(Path::parent);
    let root = root.and_then(|root| root.canonicalize().ok());
    let (Some(root), Some(name)) = (root, program.file_name()) else {
        return Ok(Vec::new());
    };
    let ours = |pid| {
        let from = exe(pid).and_then(|from| from.canonicalize().ok());
        from.is_some_and(|from| from.starts_with(&root))
    };
    let table = table()?;
    let table: Vec<_> = table.iter().map(|(p, up, n)| (*p, *up, &**n)).collect();
    let name = name.to_string_lossy();
    let found = started_by(&table, &name, host, std::process::id(), ours);
    Ok(found
        .into_iter()
        .filter_map(|pid| {
            // SAFETY: no pointers; a null handle is checked before use.
            let handle = unsafe { OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, pid) };
            if handle.is_null() {
                let refused = io::Error::last_os_error();
                // One that has gone since has no program left to ask after.
                return ours(pid).then_some(Err(refused));
            }
            // SAFETY: the handle is open, and nothing else closes it.
            let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
            // Asked now that the handle keeps the id this process's.
            ours(pid).then_some(Ok(handle))
        })
        .collect())
}

/// Every process there is: its id, its parent's, and its program's file name.
#[cfg(windows)]
fn table() -> io::Result<Vec<(u32, u32, String)>> {
    // SAFETY: no pointers.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the handle is open, and nothing else closes it.
    let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
    // SAFETY: a struct of integers, for which zeroes are values.
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
    let mut table = Vec::new();
    // SAFETY: `entry` says its own size and outlives each call.
    let mut more = unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut entry) };
    while more != 0 {
        let name = entry
            .szExeFile
            .split(|&c| c == 0)
            .next()
            .unwrap_or_default();
        let name = String::from_utf16_lossy(name);
        table.push((entry.th32ProcessID, entry.th32ParentProcessID, name));
        // SAFETY: as above.
        more = unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) };
    }
    Ok(table)
}

/// The ids in `table` (each a process, its parent and its program's name) of the processes named
/// `name` and, with a `host`, that it started: straight, or through more of them, as a brain that
/// updated itself runs the new one under the old. With a `host`, one `ours` answers for counts
/// whatever its name. Never `me`, the process asking.
#[cfg(any(windows, test))]
fn started_by(
    table: &[(u32, u32, &str)],
    name: &str,
    host: Option<&str>,
    me: u32,
    ours: impl Fn(u32) -> bool,
) -> Vec<u32> {
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    // By name, and under a host also by where its program is: an update renames the file it runs,
    // and nothing says which name the snapshot gives it then.
    let brain = |pid: u32, of: &str| same(of, name) || (host.is_some() && ours(pid));
    let hosted = |mut parent: u32, host: &str| {
        // Bounded: a parent's id may since have gone to another process, and so close a ring.
        for _ in table {
            match table.iter().find(|(pid, ..)| *pid == parent) {
                Some(&(pid, up, of)) if brain(pid, of) => parent = up,
                found => return found.is_some_and(|&(.., of)| same(of, host)),
            }
        }
        false
    };
    table
        .iter()
        .filter(|&&(pid, up, of)| {
            pid != me && brain(pid, of) && host.is_none_or(|host| hosted(up, host))
        })
        .map(|&(pid, ..)| pid)
        .collect()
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
mod end_tests {
    use super::started_by;

    /// Each process, its parent, and its program's name.
    const TABLE: &[(u32, u32, &str)] = &[
        (1, 0, "svchost.exe"),
        (10, 1, "conhost.exe"),
        (11, 10, "Brain.exe"),
        // A daemon that updated itself runs the new brain under the old.
        (12, 11, "brain.exe"),
        // An AI app's `brain mcp`, and a command typed in a shell.
        (20, 1, "claude.exe"),
        (21, 20, "brain.exe"),
        (30, 1, "cmd.exe"),
        (31, 30, "brain.exe"),
        // Its parent is gone.
        (40, 99, "brain.exe"),
        // Two ids since given out again, each now the other's parent.
        (50, 51, "brain.exe"),
        (51, 50, "brain.exe"),
        // An update renamed this one's file, and the snapshot may say so.
        (60, 10, "exe-aside"),
        (61, 60, "brain.exe"),
    ];

    /// The process whose program is in the install under another name.
    fn renamed(pid: u32) -> bool {
        pid == 60
    }

    #[test]
    fn a_hosts_processes_are_those_it_started_and_theirs_of_one_name() {
        let found = started_by(TABLE, "brain.exe", Some("CONHOST.EXE"), 0, renamed);
        assert_eq!(found, [11, 12, 60, 61]);
    }

    #[test]
    fn with_no_host_every_process_of_the_name_is_found() {
        // With no host the name alone counts: that is the tray, which no update renames.
        let found = started_by(TABLE, "brain.exe", None, 0, renamed);
        assert_eq!(found, [11, 12, 21, 31, 40, 50, 51, 61]);
    }

    #[test]
    fn the_process_that_asks_is_never_one_to_end() {
        let found = started_by(TABLE, "brain.exe", Some("conhost.exe"), 12, renamed);
        assert!(found.contains(&11) && !found.contains(&12), "{found:?}");
    }
}
