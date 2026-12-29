//! The daemon as a launchd agent: macOS only in Phase 1. Elsewhere starting and stopping are
//! unsupported, and an update finds no agent to restart. Also which processes are a brain's
//! daemon, and ending one, so that an install leaves one daemon.

use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::fs::{Privacy, create_dir_private, is_link, write_atomic};

pub const LABEL: &str = "nz.omit.brain";

/// Whether this system runs the daemon as a service.
pub const SUPPORTED: bool = cfg!(target_os = "macos");

/// What a "not installed" message tells a person to do: the signed package on macOS, the install
/// script where there is no package yet.
pub const HOW_TO_INSTALL: &str = if cfg!(target_os = "macos") {
    "install brain from brain.pkg"
} else {
    "install brain with scripts/install.sh"
};

/// What a message tells a person to do to get the daemon running here.
pub const HOW_TO_START: &str = if SUPPORTED {
    "run brain start"
} else {
    "run brain daemon in a terminal"
};

/// How often a load launchd refuses is asked, and how long apart: a job booted out a moment ago
/// may still be ending.
const LOADS: u32 = 20;
const LOAD_APART: Duration = Duration::from_millis(250);

/// `LOAD_APART`. A debug build takes `BRAIN_TEST_LOAD_APART_MS` instead when that is set, so a
/// test of a refused load waits for nothing; release builds never read it.
fn load_apart() -> Duration {
    std::env::var("BRAIN_TEST_LOAD_APART_MS")
        .ok()
        .filter(|_| cfg!(debug_assertions))
        .and_then(|ms| ms.parse().ok())
        .map_or(LOAD_APART, Duration::from_millis)
}

/// What precedes `BRAIN_HOME` in the property list, written by `plist` and read back by
/// `Launchctl::item_home`.
const HOME_KEY: &str = "<key>BRAIN_HOME</key>\n    <string>";

fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn unxml(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("&gt;", ">")
        .replace("&lt;", "<")
        .replace("&amp;", "&")
}

/// The key that makes macOS charge the login item to Brain.app.
fn tie() -> String {
    format!("<key>AssociatedBundleIdentifiers</key>\n  <string>{LABEL}</string>")
}

/// `tie`, for a program inside Brain.app.
fn association(program: &Path) -> Option<String> {
    program
        .parent()
        .is_some_and(|d| d.ends_with("Brain.app/Contents/MacOS"))
        .then(tie)
}

/// The agent's property list: runs `exe daemon` at login and again after a crash, never after a
/// clean exit, with its output in `log`.
pub fn plist(exe: &Path, log: &Path, brain_home: Option<&Path>) -> String {
    let s = |p: &Path| xml(&p.to_string_lossy());
    let env = brain_home.map_or(String::new(), |h| {
        format!(
            "  <key>EnvironmentVariables</key>\n  <dict>\n    {HOME_KEY}{}</string>\n  </dict>\n",
            s(h)
        )
    });
    let bundle = association(exe).map_or(String::new(), |key| format!("  {key}\n"));
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{LABEL}</string>
{bundle}  <key>ProgramArguments</key>
  <array>
    <string>{exe}</string>
    <string>daemon</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <dict>
    <key>SuccessfulExit</key>
    <false/>
  </dict>
  <key>ProcessType</key>
  <string>Background</string>
  <key>StandardErrorPath</key>
  <string>{log}</string>
  <key>StandardOutPath</key>
  <string>{log}</string>
{env}</dict>
</plist>
"#,
        exe = s(exe),
        log = s(log),
    )
}

/// Why the daemon is left alone: its login item is another brain's.
#[derive(Debug)]
struct AnotherBrains(String);

impl std::fmt::Display for AnotherBrains {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for AnotherBrains {}

/// Why the daemon is left alone: this brain does not run in the account's own home.
#[derive(Debug)]
struct NotTheAccounts(String);

impl std::fmt::Display for NotTheAccounts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NotTheAccounts {}

/// Whether the login item was refused because it is not this brain's to change, rather than
/// because it could not be read.
pub fn is_refusal(e: &io::Error) -> bool {
    is_another_brains(e) || e.get_ref().is_some_and(|e| e.is::<NotTheAccounts>())
}

/// Whether `start`, `stop` or a restart was refused because the login item is another brain's, for
/// a caller whose reader is not to be told of files and commands.
pub fn is_another_brains(e: &io::Error) -> bool {
    e.get_ref().is_some_and(|e| e.is::<AnotherBrains>())
}

fn agent() -> PathBuf {
    Path::new("Library/LaunchAgents").join(format!("{LABEL}.plist"))
}

/// Points `~/.local/bin/brain` and the login item of `home` at `to`, where each runs `from`;
/// anything that runs something else is left. launchd reads the item again at the next login or
/// `brain start`. A step that fails does not keep the other back.
pub fn repoint(home: &Path, from: &Path, to: &Path) -> io::Result<()> {
    // `from` may be gone, as a release with no bundle leaves it, so it is matched as written too.
    let runs_from = |path: &Path| {
        path == from
            || path
                .canonicalize()
                .is_ok_and(|p| from.canonicalize().is_ok_and(|from| p == from))
    };
    let link = home.join(".local/bin/brain");
    let linked =
        is_link(&link) && (runs_from(&link) || std::fs::read_link(&link).is_ok_and(|t| t == from));
    let link_moved = if linked { relink(&link, to) } else { Ok(()) };
    let rel = agent();
    let item = match std::fs::read_to_string(home.join(&rel)) {
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        read => moved_item(&read?, to, runs_from),
    };
    if let Some(item) = item {
        write_atomic(home, &rel, item.as_bytes(), Privacy::Normal)?;
    }
    link_moved
}

/// The login item `found` pointed at `to`, when its program is one `runs_from` knows.
fn moved_item(found: &str, to: &Path, runs_from: impl Fn(&Path) -> bool) -> Option<String> {
    let old = found
        .split_once("<key>ProgramArguments</key>")
        .and_then(|(_, rest)| rest.split_once("<string>"))
        .and_then(|(_, rest)| rest.split_once("</string>"))
        .map(|(program, _)| program)
        .filter(|program| runs_from(Path::new(&unxml(program))))?;
    let mut moved = found.replacen(
        &format!("<string>{old}</string>"),
        &format!("<string>{}</string>", xml(&to.to_string_lossy())),
        1,
    );
    // Brain's own tie to Brain.app follows the program, into a bundle or out of one.
    let arguments = "<key>ProgramArguments</key>";
    moved = moved.replacen(&format!("{}\n  {arguments}", tie()), arguments, 1);
    if !moved.contains("<key>AssociatedBundleIdentifiers</key>")
        && let Some(key) = association(to)
    {
        moved = moved.replacen(arguments, &format!("{key}\n  {arguments}"), 1);
    }
    Some(moved)
}

/// Swaps the link in one rename, through a name of this process's own, since doors started at
/// once all move it.
#[cfg(unix)]
fn relink(link: &Path, to: &Path) -> io::Result<()> {
    let next = link.with_extension(format!("next-{}", std::process::id()));
    sweep(link);
    crate::fs::remove(&next)?;
    std::os::unix::fs::symlink(to, &next)?;
    crate::fs::replace_file(&next, link)
}

/// Clears what a move that died left beside `link`. One still running keeps its own, and a
/// leftover that cannot be cleared stops nothing.
#[cfg(unix)]
fn sweep(link: &Path) {
    let prefix = link.with_extension("next-");
    let (Some(folder), Some(prefix)) = (link.parent(), prefix.file_name()) else {
        return;
    };
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let dead = name
            .to_str()
            .zip(prefix.to_str())
            .and_then(|(name, prefix)| name.strip_prefix(prefix))
            .and_then(|pid| rustix::process::Pid::from_raw(pid.parse().ok()?))
            .is_some_and(|pid| {
                rustix::process::test_kill_process(pid) == Err(rustix::io::Errno::SRCH)
            });
        if dead {
            let _ = crate::fs::remove(&entry.path());
        }
    }
}

/// Windows releases hold no bundle and make no link.
#[cfg(not(unix))]
fn relink(_: &Path, _: &Path) -> io::Result<()> {
    Ok(())
}

/// The person's one login item and the `launchctl` that loads it, named by the paths the caller
/// passes, so a test can hand it a stub.
pub struct Launchctl {
    pub program: PathBuf,
    /// The home folder this brain runs with: the one `HOME` names, when it is set.
    pub home: PathBuf,
    /// The account's own home folder, as `account_home` finds it.
    pub account_home: Option<PathBuf>,
    /// The `BRAIN_HOME` this brain runs under, if any.
    pub brain_home: Option<PathBuf>,
}

/// The advice that a refusal of `check_owner` ends with, for a caller that finds one runs already.
pub const RUN_BY_HAND: &str = "; run `brain daemon` in a terminal";

impl Launchctl {
    /// Refuses unless this brain runs with the account's own home folder and may change the login
    /// item there. launchd knows the agent by its label alone and at login loads it from that
    /// folder only, so a brain in a throwaway home would otherwise take or stop the person's own.
    /// The two are compared as written, since the login item is written from `HOME`: through a
    /// link or a relative path it could name nothing at the next login.
    /// Unsupported outside macOS, whatever the home.
    pub fn check_owner(&self) -> io::Result<()> {
        unsupported()?;
        let own = self.account_home.as_deref();
        let Some(own) = own.filter(|home| !home.as_os_str().is_empty()) else {
            return Err(io::Error::new(
                ErrorKind::NotFound,
                NotTheAccounts(format!(
                    "this account's own home folder cannot be found, so the daemon was left as it is{RUN_BY_HAND} for this brain"
                )),
            ));
        };
        if self.home != own {
            return Err(io::Error::other(NotTheAccounts(format!(
                "HOME is {}, and this account's home folder is {}; brain compares the two as written, and macOS starts login items from the account's home folder only, so the daemon was left as it is{RUN_BY_HAND} for this brain",
                self.home.display(),
                own.display()
            ))));
        }
        self.check_login_item()
    }

    /// Refuses a brain run under `BRAIN_HOME` the login item of another: there is one per person,
    /// so a scratch brain would otherwise become what starts at their next login. Their own brain,
    /// with no `BRAIN_HOME`, may always take it back.
    fn check_login_item(&self) -> io::Result<()> {
        if self.brain_home.is_none() {
            return Ok(());
        }
        match self.item_home()? {
            Some(theirs) if !self.is_mine(theirs.as_deref()) => {
                Err(io::Error::other(AnotherBrains(format!(
                    "the login item {} belongs to another brain, so it is left as it is{RUN_BY_HAND} for this one",
                    self.home.join(agent()).display()
                ))))
            }
            _ => Ok(()),
        }
    }

    /// The `BRAIN_HOME` the login item names, as it is written there: `None` with no login item,
    /// `Some(None)` for one with none.
    fn item_home(&self) -> io::Result<Option<Option<String>>> {
        let path = self.home.join(agent());
        let found = match std::fs::read_to_string(&path) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            read => {
                read.map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))?
            }
        };
        let home = found
            .split_once(HOME_KEY)
            .and_then(|(_, rest)| rest.split_once("</string>"));
        Ok(Some(home.map(|(home, _)| home.to_string())))
    }

    /// Whether `theirs`, as a login item writes it, names this brain's `BRAIN_HOME`: as paths, so
    /// a trailing slash or `.` is the same brain.
    fn is_mine(&self, theirs: Option<&str>) -> bool {
        let mine = self
            .brain_home
            .as_ref()
            .map(|home| xml(&home.to_string_lossy()));
        theirs.map(Path::new) == mine.as_deref().map(Path::new)
    }

    /// Whether the login item here is this very brain's and may be changed: the one under its
    /// `BRAIN_HOME`, or, for a brain with none, one with none. An error where there is a login
    /// item this brain may not change.
    pub fn has_own_item(&self) -> io::Result<bool> {
        if !self.home.join(agent()).try_exists()? {
            return Ok(false);
        }
        self.check_owner()?;
        Ok(self
            .item_home()?
            .is_some_and(|theirs| self.is_mine(theirs.as_deref())))
    }

    /// Whether launchd answers for this login, so that a job booted out can be loaded again.
    pub fn reaches_login(&self) -> io::Result<bool> {
        Ok(self.run(&["print", &domain()?]).is_ok())
    }

    /// Whether launchd has the agent loaded.
    pub fn is_loaded(&self) -> io::Result<bool> {
        Ok(self
            .run(&["print", &format!("{}/{LABEL}", domain()?)])
            .is_ok())
    }

    /// Unloads the agent, leaving it enabled.
    pub fn boot_out(&self) -> io::Result<()> {
        self.check_owner()?;
        self.run(&["bootout", &format!("{}/{LABEL}", domain()?)])
    }

    /// Writes the agent and loads it, replacing any agent loaded before, and lets it start at
    /// every login again.
    pub fn start(&self, plist: &str) -> io::Result<()> {
        self.check_owner()?;
        create_dir_private(&self.home.join("Library/Logs/brain"))?;
        let rel = agent();
        write_atomic(&self.home, &rel, plist.as_bytes(), Privacy::Normal)?;
        let domain = domain()?;
        let service = format!("{domain}/{LABEL}");
        self.run(&["enable", &service])?;
        let _ = self.run(&["bootout", &service]);
        let path = self.home.join(&rel);
        let load = ["bootstrap", &domain, &path.to_string_lossy()];
        let mut loaded = self.run(&load);
        for _ in 1..LOADS {
            if loaded.is_ok() {
                break;
            }
            std::thread::sleep(load_apart());
            loaded = self.run(&load);
        }
        loaded.map_err(|e| {
            io::Error::other(format!(
                "{e}. If this ran outside your desktop login (a background or SSH session, or one started before you last logged in), run `brain start` in a new Terminal window"
            ))
        })
    }

    /// Unloads the agent and keeps it from starting at the next login.
    pub fn stop(&self) -> io::Result<()> {
        self.check_owner()?;
        let service = format!("{}/{LABEL}", domain()?);
        self.run(&["bootout", &service])?;
        self.run(&["disable", &service])
    }

    /// Restarts the agent when this home has a login item and one is loaded; `Ok(false)` when
    /// either is missing, or on a system without agents. With no login item here, nothing
    /// says that what is loaded is this home's, so it is left alone.
    pub fn restart_if_loaded(&self) -> io::Result<bool> {
        if !SUPPORTED || !self.home.join(agent()).try_exists()? {
            return Ok(false);
        }
        self.check_owner()?;
        if !self.is_loaded()? {
            return Ok(false);
        }
        let service = format!("{}/{LABEL}", domain()?);
        self.run(&["kickstart", "-k", &service])
            .map_err(|e| io::Error::other(format!("{e}; `brain start` tries again")))?;
        Ok(true)
    }

    fn run(&self, args: &[&str]) -> io::Result<()> {
        let out = Command::new(&self.program).args(args).output()?;
        if out.status.success() {
            Ok(())
        } else {
            Err(io::Error::other(format!(
                "launchctl {}: {}",
                args.join(" "),
                String::from_utf8_lossy(&out.stderr).trim()
            )))
        }
    }
}

/// The `brain daemon` processes of the brain whose daemon lock is `lock`, the one holding it and
/// any waiting for it: those that have it open to write, as only a daemon does (a look at whether
/// one runs opens it to read), with `daemon` in their command line. Releases up to 0.14 record no
/// process id, so the open files are asked. `lsof` and `ps` as macOS has them.
pub fn daemons(lock: &Path) -> io::Result<Vec<u32>> {
    daemons_by(
        Command::new("/usr/sbin/lsof"),
        Command::new("/bin/ps"),
        lock,
    )
}

/// `daemons`, asking the `lsof` and `ps` given.
fn daemons_by(mut lsof: Command, mut ps: Command, lock: &Path) -> io::Result<Vec<u32>> {
    // `lsof` calls a file that is not there an error.
    if !lock.try_exists()? {
        return Ok(Vec::new());
    }
    let open = found(lsof.args(["-n", "-P", "-w", "-F", "pa", "--"]).arg(lock))?;
    let (mut pid, mut writers) = (None, Vec::new());
    for line in open.lines() {
        match line.split_at_checked(1) {
            Some(("p", of)) => pid = Some(of.to_string()),
            Some(("a", "u" | "w")) => writers.extend(pid.clone()),
            _ => {}
        }
    }
    // And `ps` an empty list.
    if writers.is_empty() {
        return Ok(Vec::new());
    }
    let listed = found(ps.args(["-ww", "-o", "pid=,command=", "-p", &writers.join(",")]))?;
    Ok(listed
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let pid = words.next()?.parse().ok()?;
            words.any(|word| word == "daemon").then_some(pid)
        })
        .collect())
}

/// What `command`, an `lsof` or a `ps`, printed. Both exit 1 and say nothing where they find
/// nothing. Any other failure is an error: read as nothing found, a daemon still running would be
/// taken for gone.
fn found(command: &mut Command) -> io::Result<String> {
    let out = command.output()?;
    let nothing = out.status.code() == Some(1) && out.stderr.is_empty();
    if !out.status.success() && !nothing {
        return Err(io::Error::other(format!(
            "{} failed ({}): {}",
            command.get_program().to_string_lossy(),
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Asks the process `pid` to end, or with `force` ends it. One that does not end shows in
/// `daemons`, so nothing is said here.
#[cfg(unix)]
pub fn end(pid: u32, force: bool) {
    use rustix::process::{Pid, Signal, kill_process};
    let signal = if force { Signal::KILL } else { Signal::TERM };
    if let Some(pid) = i32::try_from(pid).ok().and_then(Pid::from_raw) {
        let _ = kill_process(pid, signal);
    }
}

/// Nothing outside Unix asks brain to end a daemon.
#[cfg(not(unix))]
pub fn end(_pid: u32, _force: bool) {}

fn unsupported() -> io::Result<()> {
    if SUPPORTED {
        Ok(())
    } else {
        Err(io::Error::new(
            ErrorKind::Unsupported,
            "the daemon runs as a service on macOS only in this release",
        ))
    }
}

/// The account's home folder as the user database names it, whatever `HOME` says. A debug build
/// takes it from `BRAIN_TEST_ACCOUNT_HOME` when that is set, so a test can use a made-up home;
/// release builds never read it.
pub fn account_home() -> Option<PathBuf> {
    if cfg!(debug_assertions)
        && let Some(home) = std::env::var_os("BRAIN_TEST_ACCOUNT_HOME")
    {
        return Some(home.into());
    }
    user_database_home()
}

#[cfg(target_os = "macos")]
fn user_database_home() -> Option<PathBuf> {
    use nix::unistd::{Uid, User};
    Some(User::from_uid(Uid::current()).ok()??.dir)
}

#[cfg(not(target_os = "macos"))]
fn user_database_home() -> Option<PathBuf> {
    None
}

#[cfg(target_os = "macos")]
fn domain() -> io::Result<String> {
    Ok(format!("gui/{}", rustix::process::getuid().as_raw()))
}

#[cfg(not(target_os = "macos"))]
fn domain() -> io::Result<String> {
    unsupported().map(|()| String::new())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// A stand-in for `lsof` or `ps` that runs the shell `body`, whatever it is asked.
    fn stand_in(body: &str) -> Command {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", body, "stand-in"]);
        c
    }

    /// Asks the stand-ins about a lock file that is there: this test binary serves as one.
    fn asking(lsof: &str, ps: &str) -> io::Result<Vec<u32>> {
        let lock = std::env::current_exe().unwrap();
        daemons_by(stand_in(lsof), stand_in(ps), &lock)
    }

    const ONE_WRITER: &str = "printf 'p7\\nf3\\nau\\n'";

    #[test]
    fn the_writers_that_say_daemon_are_named() {
        let found = asking(ONE_WRITER, "echo '    7 /x/brain daemon'");
        assert_eq!(found.unwrap(), [7]);
    }

    #[test]
    fn an_lsof_that_fails_is_not_read_as_no_daemon() {
        for failing in ["echo 'lsof: no' >&2; exit 1", "exit 2", "kill -KILL $$"] {
            let found = asking(failing, "exit 0");
            assert!(found.is_err(), "{failing}: {found:?}");
        }
    }

    #[test]
    fn a_ps_that_fails_is_not_read_as_no_daemon() {
        for failing in ["echo 'ps: no' >&2; exit 1", "exit 2"] {
            let found = asking(ONE_WRITER, failing);
            assert!(found.is_err(), "{failing}: {found:?}");
        }
    }

    /// Both exit 1 and say nothing where they find nothing: the lock open by no one, or a writer
    /// gone before `ps` was asked.
    #[test]
    fn finding_nothing_is_no_daemon() {
        let found = asking("exit 1", "echo 'ps: asked about no one' >&2; exit 1");
        assert_eq!(found.unwrap(), [0u32; 0]);
        let found = asking(ONE_WRITER, "exit 1");
        assert_eq!(found.unwrap(), [0u32; 0]);
    }

    #[test]
    fn with_no_lock_file_no_one_is_asked() {
        let none = Path::new("/nonexistent/daemon.lock");
        let found = daemons_by(Command::new(none), Command::new(none), none);
        assert_eq!(found.unwrap(), [0u32; 0]);
    }
}
