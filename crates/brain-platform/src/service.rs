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

/// The file launchd loaded the agent from, as `launchctl print` answers it: its `path =` line, not
/// the `stdout path =` or `stderr path =` ones. None when no line says, since the answer's form is
/// not promised.
pub fn loaded_from(printed: &str) -> Option<PathBuf> {
    printed
        .lines()
        .find_map(|line| line.trim().strip_prefix("path = "))
        .map(PathBuf::from)
}

/// Why the daemon is left alone: it is another brain's.
#[derive(Debug)]
struct AnotherBrains(String);

impl std::fmt::Display for AnotherBrains {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for AnotherBrains {}

/// Whether `start`, `stop` or a restart failed because the daemon is another brain's, for a caller
/// whose reader is not to be told whose.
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
    pub home: PathBuf,
    /// The `BRAIN_HOME` this brain runs under, if any.
    pub brain_home: Option<PathBuf>,
}

impl Launchctl {
    /// Refuses when this home's login item or the loaded agent is another brain's. launchd knows
    /// the agent by its label alone, so without this a brain in a throwaway home would stop the
    /// daemon the person's own home loaded.
    fn check_owner(&self) -> io::Result<()> {
        self.is_loaded().map(drop)
    }

    /// Whether an agent is loaded, refusing as `check_owner` says. A loaded file that is gone
    /// belongs to nobody, and an answer that names no file stops nothing.
    fn is_loaded(&self) -> io::Result<bool> {
        self.check_login_item()?;
        let Ok(printed) = self.run(&["print", &service_target()?]) else {
            return Ok(false);
        };
        let Some(loaded) = loaded_from(&printed) else {
            return Ok(true);
        };
        // As written first: this home's own item is its own even where it cannot be looked at.
        let own = self.home.join(agent());
        if loaded == own {
            return Ok(true);
        }
        // Then as real paths. One that cannot be looked at may still be there, so it is left alone.
        let theirs = match loaded.canonicalize() {
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                return Ok(true);
            }
            theirs => theirs.ok(),
        };
        if theirs.is_some() && theirs == own.canonicalize().ok() {
            return Ok(true);
        }
        Err(io::Error::other(AnotherBrains(format!(
            "the loaded daemon came from {}, the login item of another home folder, so it was left as it is; run `brain daemon` in a terminal for this one. Only if that file is a leftover, move it to the Trash, then run `brain start` to have this brain's daemon in its place, now and at every login, or `brain stop` to have none",
            loaded.display()
        ))))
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
                "the login item {} belongs to another brain, so it is left as it is; run `brain daemon` in a terminal for this one",
                path.display()
            ))))
        }
    }

    /// Writes the agent and loads it, replacing any agent loaded before, and lets it start at
    /// every login again.
    pub fn start(&self, plist: &str) -> io::Result<()> {
        unsupported()?;
        self.check_owner()?;
        create_dir_private(&self.home.join("Library/Logs/brain"))?;
        let rel = agent();
        write_atomic(&self.home, &rel, plist.as_bytes(), Privacy::Normal)?;
        let domain = domain()?;
        let service = service_target()?;
        self.run(&["enable", &service])?;
        let _ = self.run(&["bootout", &service]);
        self.run(&["bootstrap", &domain, &self.home.join(&rel).to_string_lossy()])
            .map(drop)
            .map_err(|e| {
                io::Error::other(format!(
                    "{e}. If this ran outside your desktop login (a background or SSH session, or one started before you last logged in), run `brain start` in a new Terminal window"
                ))
            })
    }

    /// Unloads the agent and keeps it from starting at the next login.
    pub fn stop(&self) -> io::Result<()> {
        unsupported()?;
        self.check_owner()?;
        let service = service_target()?;
        self.run(&["bootout", &service])?;
        self.run(&["disable", &service]).map(drop)
    }

    /// Restarts the agent when this home has a login item and one is loaded; `Ok(false)` when
    /// either is missing, or on a system without agents. launchd knows the agent by its label
    /// alone, so a brain in a home with no login item of its own would otherwise restart the
    /// person's daemon.
    pub fn restart_if_loaded(&self) -> io::Result<bool> {
        if !SUPPORTED || !self.home.join(agent()).try_exists()? {
            return Ok(false);
        }
        if !self.is_loaded()? {
            return Ok(false);
        }
        let service = service_target()?;
        self.run(&["kickstart", "-k", &service])
            .map_err(|e| io::Error::other(format!("{e}; `brain start` tries again")))?;
        Ok(true)
    }

    /// What `launchctl` printed.
    fn run(&self, args: &[&str]) -> io::Result<String> {
        let out = Command::new(&self.program).args(args).output()?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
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

/// The agent as `launchctl` names it.
fn service_target() -> io::Result<String> {
    Ok(format!("{}/{LABEL}", domain()?))
}

#[cfg(target_os = "macos")]
fn domain() -> io::Result<String> {
    Ok(format!("gui/{}", rustix::process::getuid().as_raw()))
}

#[cfg(not(target_os = "macos"))]
fn domain() -> io::Result<String> {
    unsupported().map(|()| String::new())
}
