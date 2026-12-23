//! Handing this process over to another program, and whether whoever reads it is still there.

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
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
/// npm installs as `name.cmd` (Codex, Gemini CLI) is found here. One `found` does not find is an
/// error here: handed its bare name, the system would look again, and in the folder brain is in
/// where PATH has a blank entry.
pub fn tool(program: impl AsRef<OsStr>) -> std::io::Result<Command> {
    let program = program.as_ref();
    found(program).map(Command::new).ok_or_else(|| {
        let said = format!("no {} to run", Path::new(program).display());
        std::io::Error::new(std::io::ErrorKind::NotFound, said)
    })
}

/// Where `program` is on PATH, as `tool` runs it, or `None` when it is not there. One named with
/// its folder is that file, looked for nowhere else.
pub fn found(program: impl AsRef<OsStr>) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    on_path(program.as_ref(), &path, EXTS)
}

/// The endings Windows runs a bare name by; elsewhere a name is run as it is.
const EXTS: &[&str] = if cfg!(windows) {
    &["exe", "cmd", "bat"]
} else {
    &[]
};

/// The first runnable `program` in a folder of `path`: `program.<ext>`, trying `exts` in order,
/// or `program` itself when `exts` is empty or it ends in one of them already. A blank entry of
/// `path`, which a shell reads as the folder it is in, is passed over: what happens to be there is
/// no installed tool.
fn on_path(program: &OsStr, path: &OsStr, exts: &[&str]) -> Option<PathBuf> {
    let named = Path::new(program);
    let ended = named
        .extension()
        .is_some_and(|e| exts.iter().any(|ext| e.eq_ignore_ascii_case(ext)));
    let names: Vec<OsString> = if exts.is_empty() || ended {
        vec![program.to_os_string()]
    } else {
        exts.iter()
            .map(|ext| {
                let mut name = program.to_os_string();
                name.push(".");
                name.push(ext);
                name
            })
            .collect()
    };
    let folders: Vec<PathBuf> = match named.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => vec![PathBuf::new()],
        _ => std::env::split_paths(path)
            .filter(|dir| !dir.as_os_str().is_empty())
            .collect(),
    };
    folders
        .iter()
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|at| at.is_file() && (!exts.is_empty() || executable(at)))
}

/// Whether this person may run the file `at`: on Unix the system is asked, since an executable bit
/// may be there for someone else alone.
fn executable(at: &Path) -> bool {
    #[cfg(unix)]
    {
        rustix::fs::access(at, rustix::fs::Access::EXEC_OK).is_ok()
    }
    #[cfg(not(unix))]
    {
        at.is_file()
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
        assert_eq!(found, Some(dir.path().join("codex.cmd")));
    }

    #[test]
    fn exe_wins_over_cmd_in_the_same_folder() {
        let dir = tempfile::tempdir().unwrap();
        put(dir.path(), "codex.cmd", "");
        put(dir.path(), "codex.exe", "");
        let path = std::env::join_paths([dir.path()]).unwrap();
        let found = on_path(OsStr::new("codex"), &path, ALL);
        assert_eq!(found, Some(dir.path().join("codex.exe")));
    }

    #[test]
    fn the_first_folder_on_path_wins_over_a_later_exe() {
        let (first, later) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        put(first.path(), "codex.cmd", "");
        put(later.path(), "codex.exe", "");
        let path = std::env::join_paths([first.path(), later.path()]).unwrap();
        let found = on_path(OsStr::new("codex"), &path, ALL);
        assert_eq!(found, Some(first.path().join("codex.cmd")));
    }

    #[test]
    fn a_tool_that_is_not_there_is_not_found() {
        let gone = tool("brain-has-no-such-tool").unwrap_err();
        assert_eq!(gone.kind(), std::io::ErrorKind::NotFound);
        let dir = tempfile::tempdir().unwrap();
        let path = std::env::join_paths([dir.path()]).unwrap();
        assert_eq!(on_path(OsStr::new("codex"), &path, &["exe", "cmd"]), None);
        assert_eq!(on_path(OsStr::new("codex"), &path, EXTS), None);
    }

    /// Unix runs a tool by its bare name, as `sh` is run here.
    #[cfg(unix)]
    #[test]
    fn a_bare_name_that_can_be_run_is_found_as_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let path = std::env::join_paths([dir.path(), Path::new("/bin")]).unwrap();
        assert_eq!(
            on_path(OsStr::new("sh"), &path, EXTS),
            Some(PathBuf::from("/bin/sh"))
        );
    }

    /// A file that cannot be run is no tool, though it carries the name.
    #[cfg(unix)]
    #[test]
    fn a_file_that_cannot_be_run_is_not_found() {
        let dir = tempfile::tempdir().unwrap();
        write_atomic(dir.path(), Path::new("codex"), b"", Privacy::Normal).unwrap();
        let path = std::env::join_paths([dir.path()]).unwrap();
        assert_eq!(on_path(OsStr::new("codex"), &path, EXTS), None);
    }

    /// Tests run in the crate's folder, which holds `Cargo.toml`.
    #[test]
    fn a_blank_entry_of_path_is_not_the_folder_brain_is_in() {
        assert!(Path::new("Cargo.toml").is_file());
        let empty = tempfile::tempdir().unwrap();
        let blank = std::env::join_paths([Path::new(""), empty.path(), Path::new("")]).unwrap();
        for path in [OsStr::new(""), &blank] {
            assert_eq!(on_path(OsStr::new("Cargo"), path, &["toml"]), None);
        }
    }

    #[test]
    fn a_program_named_with_its_folder_is_looked_for_there_alone() {
        let dir = tempfile::tempdir().unwrap();
        crate::fs::create_dir_private(&dir.path().join("src")).unwrap();
        put(&dir.path().join("src"), "lib.rs", "");
        let path = std::env::join_paths([dir.path()]).unwrap();
        // This crate has a `src/lib.rs` too, and it is the one named.
        let named = Path::new("src").join("lib.rs");
        assert_eq!(on_path(named.as_os_str(), &path, &["rs"]), Some(named));
        let gone = Path::new("no-such-folder").join("lib.rs");
        assert_eq!(on_path(gone.as_os_str(), &path, &["rs"]), None);
    }

    /// What `found` asks on Windows: the `.cmd` shim npm installs.
    #[cfg(windows)]
    #[test]
    fn a_cmd_shim_is_found_by_the_windows_endings() {
        let dir = tempfile::tempdir().unwrap();
        put(dir.path(), "codex.cmd", "");
        let path = std::env::join_paths([dir.path()]).unwrap();
        assert_eq!(
            on_path(OsStr::new("codex"), &path, EXTS),
            Some(dir.path().join("codex.cmd"))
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
            .unwrap()
            .args(["mcp", "add"])
            .status()
            .unwrap();
        assert!(status.success());
        assert!(std::fs::read_to_string(said).unwrap().contains("mcp add"));
    }
}
