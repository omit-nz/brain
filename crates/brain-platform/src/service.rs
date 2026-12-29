//! The daemon as a launchd agent: macOS only in Phase 1. Elsewhere starting and stopping are
//! unsupported, and an update finds no agent to restart.

use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::fs::{Privacy, create_dir_private, write_atomic};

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

/// What precedes `BRAIN_HOME` in the property list, written by `plist` and read back by
/// `Launchctl::check_login_item`.
const HOME_KEY: &str = "<key>BRAIN_HOME</key>\n    <string>";

fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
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
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{LABEL}</string>
  <key>ProgramArguments</key>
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

/// Whether `start`, `stop` or a restart was refused because the login item is another brain's, for
/// a caller whose reader is not to be told of files and commands.
pub fn is_another_brains(e: &io::Error) -> bool {
    e.get_ref().is_some_and(|e| e.is::<AnotherBrains>())
}

fn agent() -> PathBuf {
    Path::new("Library/LaunchAgents").join(format!("{LABEL}.plist"))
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
                format!(
                    "this account's own home folder cannot be found, so the daemon was left as it is{RUN_BY_HAND} for this brain"
                ),
            ));
        };
        if self.home != own {
            return Err(io::Error::other(format!(
                "HOME is {}, and this account's home folder is {}; brain compares the two as written, and macOS starts login items from the account's home folder only, so the daemon was left as it is{RUN_BY_HAND} for this brain",
                self.home.display(),
                own.display()
            )));
        }
        self.check_login_item()
    }

    /// Refuses a brain run under `BRAIN_HOME` the login item of another: there is one per person,
    /// so a scratch brain would otherwise become what starts at their next login. Their own brain,
    /// with no `BRAIN_HOME`, may always take it back.
    fn check_login_item(&self) -> io::Result<()> {
        let Some(brain_home) = &self.brain_home else {
            return Ok(());
        };
        let path = self.home.join(agent());
        let found = match std::fs::read_to_string(&path) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            read => {
                read.map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))?
            }
        };
        let mine = xml(&brain_home.to_string_lossy());
        let theirs = found
            .split_once(HOME_KEY)
            .and_then(|(_, rest)| rest.split_once("</string>"));
        // As paths, so a trailing slash or `.` is the same brain.
        if theirs.is_some_and(|(theirs, _)| Path::new(theirs) == Path::new(&mine)) {
            Ok(())
        } else {
            Err(io::Error::other(AnotherBrains(format!(
                "the login item {} belongs to another brain, so it is left as it is{RUN_BY_HAND} for this one",
                path.display()
            ))))
        }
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
        self.run(&["bootstrap", &domain, &self.home.join(&rel).to_string_lossy()])
            .map_err(|e| {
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
        let service = format!("{}/{LABEL}", domain()?);
        if self.run(&["print", &service]).is_err() {
            return Ok(false);
        }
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

/// The account's own home folder, asked of the system and of no variable.
#[cfg(unix)]
pub(crate) fn user_database_home() -> Option<PathBuf> {
    use nix::unistd::{Uid, User};
    Some(User::from_uid(Uid::current()).ok()??.dir)
}

/// Not asked for on Windows: the system names the profile's folders by `USERPROFILE`, and gives none
/// under the made-up one a test sets.
#[cfg(windows)]
pub(crate) fn user_database_home() -> Option<PathBuf> {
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
