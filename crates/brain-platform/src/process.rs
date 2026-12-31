//! Handing this process over to another program, and whether whoever reads it is still there.

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::Path;
use std::process::Command;
use std::thread::JoinHandle;

/// Starts `program` with `args`, its standard streams on nothing, so it outlives the process that
/// started it and holds no pipe of it; on Unix in a process group of its own, so a signal to the
/// starter's group does not reach it. It keeps the user, the login session, the environment less
/// the variables `unset` names, and the working folder. A thread reaps it while this process lives, and has finished once the
/// program has ended; once this process is gone, the system does.
pub fn detach(program: &Path, args: &[&OsStr], unset: &[OsString]) -> io::Result<JoinHandle<()>> {
    let mut c = Command::new(program);
    for name in unset {
        c.env_remove(name);
    }
    c.args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut c, 0);
    let mut child = c.spawn()?;
    Ok(std::thread::spawn(move || {
        let _ = child.wait();
    }))
}

/// Whether this process runs as the user who owns `folder`; one that is not there is no one
/// else's. A debug build takes the user id from `BRAIN_TEST_UID`; release builds never read it.
#[cfg(unix)]
pub fn runs_as_owner(folder: &Path) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let user = std::env::var("BRAIN_TEST_UID")
        .ok()
        .filter(|_| cfg!(debug_assertions))
        .and_then(|uid| uid.parse().ok())
        .unwrap_or_else(|| rustix::process::geteuid().as_raw());
    match std::fs::metadata(folder) {
        Ok(meta) => Ok(meta.uid() == user),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e),
    }
}

/// Windows has no user ids, and nothing there asks.
#[cfg(not(unix))]
pub fn runs_as_owner(_folder: &Path) -> io::Result<bool> {
    Ok(true)
}

/// `text` as one word for a POSIX shell: in single quotes, each `'` closed, escaped and reopened.
pub fn posix_word(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// `text` as one word of a command a person types on this system. One no shell would read as more
/// than a name is as it is, so it works in cmd too; any other is quoted for PowerShell on Windows,
/// else for a POSIX shell.
pub fn shell_word(text: &str) -> String {
    let plain = |c: char| c.is_alphanumeric() || "-_./".contains(c);
    if !text.is_empty() && text.chars().all(plain) {
        text.to_string()
    } else if cfg!(windows) {
        powershell_word(text)
    } else {
        posix_word(text)
    }
}

/// Whether PowerShell ends a single quoted string at `c`: at a typographic single quote as at the
/// plain one.
pub fn powershell_quote(c: char) -> bool {
    c == '\'' || ('\u{2018}'..='\u{201B}').contains(&c)
}

/// `text` as one word for PowerShell, which reads a quote mark that is doubled as itself.
fn powershell_word(text: &str) -> String {
    let mut word = String::from("'");
    for c in text.chars() {
        word.push(c);
        if powershell_quote(c) {
            word.push(c);
        }
    }
    word + "'"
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

/// Every file and folder this process makes from now on is its owner's alone, a library's among
/// them. Windows takes a folder's ACL instead, so there it does nothing.
pub fn private_umask() {
    #[cfg(unix)]
    rustix::process::umask(rustix::fs::Mode::RWXG | rustix::fs::Mode::RWXO);
}

/// Puts the calling thread behind the work a person waits on. Utility, not background: a
/// background thread on a busy Mac barely runs, and one holding a database's write lock would
/// hold up that work instead. Says whether the system took it: elsewhere this does nothing.
pub fn give_way() -> bool {
    // SAFETY: changes only the calling thread's priority and takes no pointer.
    #[cfg(target_os = "macos")]
    return unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0) == 0
    };
    #[cfg(not(target_os = "macos"))]
    false
}

#[cfg(all(test, target_os = "macos"))]
mod priority {
    fn class() -> libc::qos_class_t {
        let mut class = libc::qos_class_t::QOS_CLASS_UNSPECIFIED;
        let mut relative = 0;
        // SAFETY: both pointers are to locals of the types asked for.
        unsafe {
            libc::pthread_get_qos_class_np(libc::pthread_self(), &mut class, &mut relative);
        }
        class
    }

    #[test]
    fn giving_way_lowers_the_calling_thread_alone() {
        let before = class() as u32;
        let lowered = std::thread::spawn(|| {
            super::give_way();
            class() as u32
        });
        assert_eq!(
            lowered.join().unwrap(),
            libc::qos_class_t::QOS_CLASS_UTILITY as u32
        );
        assert_eq!(class() as u32, before);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_is_quoted_for_each_shell() {
        let label = "ana\u{2019}s $home 'x'";
        assert_eq!(posix_word(label), "'ana\u{2019}s $home '\\''x'\\'''");
        assert_eq!(powershell_word(label), "'ana\u{2019}\u{2019}s $home ''x'''");
        let here = if cfg!(windows) {
            powershell_word(label)
        } else {
            posix_word(label)
        };
        assert_eq!(shell_word(label), here);
    }

    /// A plain word is typed as it is, so it is the same in every shell, cmd among them.
    #[test]
    fn a_plain_word_is_not_quoted() {
        for plain in ["everyday", "-spare", "0-inbox/caf\u{e9}_2.x"] {
            assert_eq!(shell_word(plain), plain);
        }
        assert_eq!(shell_word("joint savings"), "'joint savings'");
        assert_eq!(shell_word(""), "''");
        for read in ["o'brien", "a;b", "$x", "a b"] {
            assert_ne!(shell_word(read), read);
        }
    }
}
