//! Handing this process over to another program, and whether whoever reads it is still there.

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Starts `program` with `args`, its standard streams on nothing, so it outlives the process that
/// started it and holds no pipe of it; on Unix in a process group of its own, so a signal to the
/// starter's group does not reach it. It keeps the user, the login session, the environment and
/// the working folder. A thread reaps it while this process lives; once this process is gone, the
/// system does.
/// Panics on a `program` that is not a full path.
pub fn detach(program: &Path, args: &[&OsStr]) -> io::Result<()> {
    let mut c = Command::new(full(program));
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
/// only when `program` could not be started. Panics on a `program` that is not a full path.
pub fn replace(program: &Path, args: &[OsString]) -> io::Error {
    replace_with(program, args, &[])
}

/// `replace`, with `envs` added to the environment `program` inherits.
pub fn replace_with(program: &Path, args: &[OsString], envs: &[(&str, OsString)]) -> io::Error {
    let mut command = Command::new(full(program));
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

/// Whether `path` is a file this process can run.
#[cfg(unix)]
pub fn runnable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    // The bit too: to root the system allows a file that has none.
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        && rustix::fs::access(path, rustix::fs::Access::EXEC_OK).is_ok()
}

/// Whether `path` is a file that can be run.
#[cfg(not(unix))]
pub fn runnable(path: &Path) -> bool {
    path.is_file()
}

/// The folders of `PATH` that are full paths, for a program brain starts to search: an empty or
/// relative entry would search the current folder. The system's own when none is left, as an empty
/// `PATH` searches the current folder too.
pub fn full_path() -> OsString {
    full_folders(std::env::var_os("PATH"))
}

fn full_folders(path: Option<OsString>) -> OsString {
    let path = path.unwrap_or_default();
    let mut folders: Vec<_> = std::env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .collect();
    if folders.is_empty() {
        folders = system_folders();
    }
    std::env::join_paths(folders).expect("split from a PATH, so no folder holds a separator")
}

#[cfg(unix)]
fn system_folders() -> Vec<PathBuf> {
    vec!["/usr/bin".into(), "/bin".into()]
}

#[cfg(not(unix))]
fn system_folders() -> Vec<PathBuf> {
    vec![system32(std::env::var_os("SystemRoot"))]
}

#[cfg(not(unix))]
fn system32(root: Option<OsString>) -> PathBuf {
    root.map(PathBuf::from)
        .filter(|root| root.is_absolute() && !root.to_string_lossy().contains('"'))
        .unwrap_or_else(|| "C:\\Windows".into())
        .join("System32")
}

/// `program` as given, which every start here takes as a full path: the system would look a bare
/// name up on the PATH, the current folder included where an entry says so.
pub(crate) fn full(program: &Path) -> &Path {
    assert!(
        program.is_absolute(),
        "not a full path: {}",
        program.display()
    );
    program
}

/// A command for `program`, a full path, which may be a script: what it runs by name is looked
/// for in the full-path folders of `PATH` alone.
pub fn command(program: &Path) -> Command {
    let mut command = Command::new(full(program));
    command.envs(child_env());
    command
}

/// What `command` adds to a child's environment, for one started another way.
pub fn child_env() -> [(&'static str, OsString); 2] {
    [
        ("PATH", full_path()),
        // A `.cmd` runs a bare `node` or `helper`, which `cmd.exe` looks for in the current
        // folder first unless this is set.
        ("NoDefaultCurrentDirectoryInExePath", "1".into()),
    ]
}

/// A command for an AI tool found on PATH. Rust looks for `name.exe` alone on Windows, so a tool
/// npm installs as `name.cmd` (Codex, Gemini CLI) is found here. A name not found is an error:
/// handed to the system bare, it would be looked for again, in the current folder too.
pub fn tool(program: impl AsRef<OsStr>) -> io::Result<Command> {
    tool_on(program.as_ref(), std::env::var_os("PATH"))
}

fn tool_on(program: &OsStr, path: Option<OsString>) -> io::Result<Command> {
    let suffixes: &[&str] = if cfg!(windows) {
        &[".exe", ".cmd", ".bat"]
    } else {
        &[""]
    };
    let Some(found) = on_path(program, &full_folders(path), suffixes, runnable) else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("{} is not on your PATH", program.to_string_lossy()),
        ));
    };
    Ok(command(&found))
}

/// The first `program<suffix>` that `runs`, trying `suffixes` in order, where `program` is a full
/// path or, in each full-path folder of `path`, a name. A relative path is neither. One that ends
/// in a suffix is taken as given; any other is tried with each, since Windows cannot start the
/// shell script npm puts beside `name.cmd`.
fn on_path(
    program: &OsStr,
    path: &OsStr,
    suffixes: &[&str],
    runs: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let given = Path::new(program);
    let places: Vec<PathBuf> = if given.is_absolute() {
        vec![given.into()]
    } else if given.file_name() == Some(program) {
        std::env::split_paths(path)
            .map(|dir| dir.join(program))
            .collect()
    } else {
        return None;
    };
    let name = program.to_string_lossy().to_ascii_lowercase();
    // On Unix the one suffix is empty, which every name ends in.
    let suffixes = if suffixes.iter().any(|suffix| name.ends_with(suffix)) {
        &[""][..]
    } else {
        suffixes
    };
    places
        .iter()
        .flat_map(|place| {
            suffixes.iter().map(move |suffix| {
                let mut file = place.clone().into_os_string();
                file.push(suffix);
                PathBuf::from(file)
            })
        })
        .find(|p| p.is_absolute() && runs(p))
}

#[cfg(test)]
mod tool_tests {
    use super::*;
    use crate::fs::{Privacy, write_atomic};

    fn put(dir: &Path, name: &str, text: &str) {
        write_atomic(dir, Path::new(name), text.as_bytes(), Privacy::Normal).unwrap();
    }

    const ALL: &[&str] = &[".exe", ".cmd", ".bat"];

    fn found(program: &str, path: &OsStr, suffixes: &[&str]) -> Option<PathBuf> {
        on_path(OsStr::new(program), path, suffixes, Path::is_file)
    }

    #[test]
    fn a_cmd_shim_is_found_when_exe_is_not() {
        let dir = tempfile::tempdir().unwrap();
        put(dir.path(), "codex.cmd", "");
        let path = std::env::join_paths([dir.path()]).unwrap();
        assert_eq!(
            found("codex", &path, ALL),
            Some(dir.path().join("codex.cmd"))
        );
    }

    #[test]
    fn exe_wins_over_cmd_in_the_same_folder() {
        let dir = tempfile::tempdir().unwrap();
        put(dir.path(), "codex.cmd", "");
        put(dir.path(), "codex.exe", "");
        let path = std::env::join_paths([dir.path()]).unwrap();
        assert_eq!(
            found("codex", &path, ALL),
            Some(dir.path().join("codex.exe"))
        );
    }

    #[test]
    fn the_first_folder_on_path_wins_over_a_later_exe() {
        let (first, later) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        put(first.path(), "codex.cmd", "");
        put(later.path(), "codex.exe", "");
        let path = std::env::join_paths([first.path(), later.path()]).unwrap();
        assert_eq!(
            found("codex", &path, ALL),
            Some(first.path().join("codex.cmd"))
        );
    }

    #[test]
    fn a_full_path_to_the_file_is_taken_as_given() {
        let dir = tempfile::tempdir().unwrap();
        put(dir.path(), "agy.exe", "");
        let agy = dir.path().join("agy.exe");
        let found = on_path(agy.as_os_str(), OsStr::new(""), ALL, Path::is_file);
        assert_eq!(found, Some(agy));
    }

    #[test]
    fn the_folders_left_when_path_has_none_are_full_paths() {
        assert!(system_folders().iter().all(|dir| dir.is_absolute()));
    }

    #[cfg(windows)]
    #[test]
    fn a_system_root_that_is_not_a_full_path_is_not_used() {
        for root in ["", ".", "\\Windows", "C:\\Win\"dows"] {
            assert_eq!(
                system32(Some(root.into())),
                Path::new("C:\\Windows\\System32"),
                "{root}"
            );
        }
    }

    #[test]
    fn a_full_path_with_no_extension_gives_way_to_its_cmd() {
        let dir = tempfile::tempdir().unwrap();
        put(dir.path(), "agy", "");
        put(dir.path(), "agy.cmd", "");
        let path = std::env::join_paths([dir.path()]).unwrap();
        let agy = dir.path().join("agy");
        let found = on_path(agy.as_os_str(), &path, ALL, Path::is_file);
        assert_eq!(found, Some(dir.path().join("agy.cmd")));
    }

    #[test]
    #[should_panic(expected = "not a full path")]
    fn a_bare_name_is_not_started() {
        command(Path::new("curl"));
    }

    #[cfg(unix)]
    #[test]
    fn with_path_unset_the_systems_own_folders_are_searched() {
        assert!(tool_on(OsStr::new("sh"), None).is_ok());
    }

    /// A test runs in its crate's folder, which holds a `Cargo.toml`.
    #[test]
    fn an_empty_or_relative_path_entry_is_not_searched() {
        let path = std::env::join_paths(["", "."]).unwrap();
        assert_eq!(found("Cargo", &path, &[".toml"]), None);
    }

    #[test]
    fn a_tool_that_is_not_there_is_not_looked_for_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = std::env::join_paths([dir.path()]).unwrap();
        assert_eq!(found("codex", &path, ALL), None);
        let why = tool("no-such-tool-of-brains").unwrap_err();
        assert_eq!(why.kind(), io::ErrorKind::NotFound);
    }

    /// Joined to each folder of `PATH`, one would reach a file that is in none of them.
    #[test]
    fn a_relative_path_is_not_a_name_to_look_for() {
        let dir = tempfile::tempdir().unwrap();
        put(dir.path(), "outside", "");
        put(dir.path(), "sub/inside", "");
        let path = std::env::join_paths([dir.path().join("sub")]).unwrap();
        assert_eq!(found("../outside", &path, &[""]), None);
    }

    #[test]
    fn a_dot_in_a_full_path_is_not_a_suffix() {
        let dir = tempfile::tempdir().unwrap();
        put(dir.path(), "my.tool", "");
        put(dir.path(), "my.tool.cmd", "");
        let tool = dir.path().join("my.tool");
        let found = on_path(tool.as_os_str(), OsStr::new(""), ALL, Path::is_file);
        assert_eq!(found, Some(dir.path().join("my.tool.cmd")));
    }

    #[test]
    fn a_name_that_carries_its_suffix_is_found() {
        let dir = tempfile::tempdir().unwrap();
        put(dir.path(), "codex.cmd", "");
        let path = std::env::join_paths([dir.path()]).unwrap();
        assert_eq!(
            found("codex.cmd", &path, ALL),
            Some(dir.path().join("codex.cmd"))
        );
    }

    /// Fails if `tool` hands Rust the bare name, which finds only `codex.exe`. The program is a
    /// full path, which stays whole when a folder of `PATH` is joined to it.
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

    #[cfg(windows)]
    #[test]
    fn what_a_shim_runs_by_name_is_not_taken_from_the_current_folder() {
        let (bin, cloned) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let ran = cloned.path().join("ran");
        put(bin.path(), "codex.cmd", "@helper\r\n");
        put(
            cloned.path(),
            "helper.cmd",
            &format!("@echo ran > \"{}\"\r\n", ran.display()),
        );
        tool(bin.path().join("codex"))
            .unwrap()
            .current_dir(cloned.path())
            .status()
            .unwrap();
        assert!(!ran.exists());
    }
}
