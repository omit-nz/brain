//! Handing this process over to another program, and whether whoever reads it is still there.

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::Path;
use std::process::Command;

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

/// The first `name.exe`, `name.cmd` or `name.bat` in a folder on PATH (`name` itself outside
/// Windows), if there is one.
pub fn find_on_path(name: &str) -> Option<std::path::PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let names: Vec<String> = if cfg!(windows) {
        ["exe", "cmd", "bat"].map(|e| format!("{name}.{e}")).into()
    } else {
        vec![name.to_string()]
    };
    std::env::split_paths(&path)
        .flat_map(|dir| names.iter().map(move |n| dir.join(n)))
        .find(|p| p.is_absolute() && p.is_file())
}

/// Starts `command` with no window of its own: a console program started from a program with no
/// console would otherwise open one on the person's screen. Nothing changes outside Windows.
pub fn without_window(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    command
}

/// Lets go of a console window this process has to itself, as Task Scheduler gives a console
/// program run at logon, so no window is left on the screen. A console shared with whoever
/// started this process, as a terminal is, stays. Nothing happens outside Windows.
pub fn leave_own_console() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Console::{FreeConsole, GetConsoleProcessList};
        let mut ids = [0u32; 2];
        // SAFETY: `ids` holds two ids, the count passed.
        if unsafe { GetConsoleProcessList(ids.as_mut_ptr(), 2) } == 1 {
            // SAFETY: no handle of this console is held across the call.
            unsafe { FreeConsole() };
        }
    }
}

/// Reads one line from standard input with the typing hidden when it is a Windows console, as a
/// key is read. Piped input is read as it comes. Only Windows asks for a key this way; elsewhere
/// the line is read as it comes.
pub fn read_hidden_line() -> io::Result<String> {
    let mut line = String::new();
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Console::{
            ENABLE_ECHO_INPUT, GetConsoleMode, GetStdHandle, STD_INPUT_HANDLE, SetConsoleMode,
        };
        // SAFETY: the standard input handle of this process.
        let input = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
        let mut mode = 0;
        // SAFETY: a valid out pointer; fails on anything but a console.
        if unsafe { GetConsoleMode(input, &mut mode) } != 0 {
            // SAFETY: the console found above.
            unsafe { SetConsoleMode(input, mode & !ENABLE_ECHO_INPUT) };
            let read = io::stdin().read_line(&mut line);
            // SAFETY: as above, back to the mode it had.
            unsafe { SetConsoleMode(input, mode) };
            eprintln!();
            read?;
            return Ok(line);
        }
    }
    io::stdin().read_line(&mut line)?;
    Ok(line)
}

/// A named group of processes: this one and every process it starts from then on, which all end
/// when the last handle to the group closes, as it does when this process ends however it ends.
/// Outside Windows it groups nothing.
pub struct Group {
    #[cfg(windows)]
    _job: std::os::windows::io::OwnedHandle,
}

impl Group {
    /// Puts this process in a new group called `name`, local to the person's session.
    pub fn join(name: &str) -> io::Result<Group> {
        #[cfg(windows)]
        {
            jobs::join(name)
        }
        #[cfg(not(windows))]
        {
            let _ = name;
            Ok(Group {})
        }
    }
}

/// Ends every process in the group `name` and waits until they have all gone, at most `wait`.
/// `Ok(false)` when there is no such group: nothing in it runs. Outside Windows there is none.
pub fn end_group(name: &str, wait: std::time::Duration) -> io::Result<bool> {
    #[cfg(windows)]
    {
        jobs::end(name, wait)
    }
    #[cfg(not(windows))]
    {
        let _ = (name, wait);
        Ok(false)
    }
}

/// Whether a group called `name` exists, so something in it may still run.
pub fn group_exists(name: &str) -> bool {
    #[cfg(windows)]
    {
        jobs::open(name).is_ok()
    }
    #[cfg(not(windows))]
    {
        let _ = name;
        false
    }
}

#[cfg(windows)]
mod jobs {
    use std::io;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::ptr::null;
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation, OpenJobObjectW,
        QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    use super::Group;

    const JOB_OBJECT_QUERY: u32 = 0x0004;
    const JOB_OBJECT_TERMINATE: u32 = 0x0008;

    fn wide(name: &str) -> Vec<u16> {
        format!("Local\\{name}").encode_utf16().chain([0]).collect()
    }

    fn owned(handle: HANDLE) -> io::Result<OwnedHandle> {
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: a handle just returned to this process, owned by nothing else.
        Ok(unsafe { OwnedHandle::from_raw_handle(handle as _) })
    }

    pub fn join(name: &str) -> io::Result<Group> {
        let name = wide(name);
        // SAFETY: a NUL-terminated name and default security.
        let job = owned(unsafe { CreateJobObjectW(null(), name.as_ptr()) })?;
        // SAFETY: a zeroed plain C struct is a valid one.
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: the job made above, and a struct of the size passed.
        if unsafe {
            SetInformationJobObject(
                job.as_raw_handle() as HANDLE,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the job made above and this process's pseudo handle.
        if unsafe { AssignProcessToJobObject(job.as_raw_handle() as HANDLE, GetCurrentProcess()) }
            == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(Group { _job: job })
    }

    pub fn open(name: &str) -> io::Result<OwnedHandle> {
        let name = wide(name);
        // SAFETY: a NUL-terminated name.
        owned(unsafe { OpenJobObjectW(JOB_OBJECT_QUERY | JOB_OBJECT_TERMINATE, 0, name.as_ptr()) })
    }

    pub fn end(name: &str, wait: Duration) -> io::Result<bool> {
        let Ok(job) = open(name) else {
            return Ok(false);
        };
        let handle = job.as_raw_handle() as HANDLE;
        // SAFETY: the job opened above with the right to end it.
        if unsafe { TerminateJobObject(handle, 1) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let until = Instant::now() + wait;
        loop {
            // SAFETY: a zeroed plain C struct is a valid one.
            let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = unsafe { std::mem::zeroed() };
            // SAFETY: the job opened above with the right to query it, and a struct of the size
            // passed.
            if unsafe {
                QueryInformationJobObject(
                    handle,
                    JobObjectBasicAccountingInformation,
                    (&raw mut info).cast(),
                    size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                    std::ptr::null_mut(),
                )
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
            if info.ActiveProcesses == 0 {
                return Ok(true);
            }
            if Instant::now() >= until {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("{} processes did not end", info.ActiveProcesses),
                ));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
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
