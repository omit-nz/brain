//! The daemon as a launchd agent: macOS only in Phase 1. Elsewhere starting and stopping are
//! unsupported, and an update finds no agent to restart.

use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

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

/// The key of `BRAIN_HOME` in the property list, and what stands between it and its value:
/// written by `plist`, read back by `Launchctl`.
const HOME_KEY: &str = "<key>BRAIN_HOME</key>";
const HOME_VALUE: &str = "\n    <string>";

/// What stands before the priority class in the property list: written by `plist`, read back by
/// `raise_priority`.
const PROCESS_TYPE: &str = "<key>ProcessType</key>\n  <string>";

/// `launchctl print`'s exit status for a service it has not loaded.
const NOT_LOADED: i32 = 113;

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
            "  <key>EnvironmentVariables</key>\n  <dict>\n    {HOME_KEY}{HOME_VALUE}{}</string>\n  </dict>\n",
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
  {PROCESS_TYPE}Standard</string>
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

fn agent() -> PathBuf {
    Path::new("Library/LaunchAgents").join(format!("{LABEL}.plist"))
}

/// What `Launchctl::uninstall` found.
pub enum LoginItem {
    Absent,
    Removed,
    Anothers,
    /// This home's was deleted, and launchd left alone: what it has loaded is this other file.
    LoadedElsewhere(PathBuf),
    /// launchd could not be asked whether it is loaded, for this reason, so it was kept.
    Unasked(io::Error),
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
    /// Refuses a brain run under `BRAIN_HOME` the login item of another: there is one per person,
    /// so a scratch brain would otherwise become what starts at their next login. Their own brain,
    /// with no `BRAIN_HOME`, may always take it back.
    fn check_owner(&self) -> io::Result<()> {
        if self.anothers()? {
            return Err(io::Error::other(format!(
                "the login item {} belongs to another brain, so it is left as it is; run `brain daemon` in a terminal for this one",
                self.home.join(agent()).display()
            )));
        }
        Ok(())
    }

    fn anothers(&self) -> io::Result<bool> {
        let Some(brain_home) = &self.brain_home else {
            return Ok(false);
        };
        let path = self.home.join(agent());
        let found = match std::fs::read_to_string(&path) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
            read => {
                read.map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))?
            }
        };
        let mine = xml(&brain_home.to_string_lossy());
        let theirs = found
            .split_once(HOME_KEY)
            .and_then(|(_, rest)| rest.strip_prefix(HOME_VALUE))
            .and_then(|rest| rest.split_once("</string>"));
        // As paths, so a trailing slash or `.` is the same brain.
        Ok(!theirs.is_some_and(|(theirs, _)| Path::new(theirs) == Path::new(&mine)))
    }

    /// Rewrites a login item an earlier release wrote to run in the background, which macOS
    /// barely runs on a busy computer. Only the file: launchd reads it at the next login or
    /// `start`, and loading it now would stop the daemon doing this. `Ok(false)` when there is
    /// nothing to change, or the item is another brain's.
    pub fn raise_priority(&self) -> io::Result<bool> {
        let path = self.home.join(agent());
        if !path.try_exists()? || self.anothers()? {
            return Ok(false);
        }
        let written = std::fs::read_to_string(&path)?;
        let raised = written.replace(
            &format!("{PROCESS_TYPE}Background<"),
            &format!("{PROCESS_TYPE}Standard<"),
        );
        if raised == written {
            return Ok(false);
        }
        write_atomic(&self.home, &agent(), raised.as_bytes(), Privacy::Normal)?;
        Ok(true)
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
        unsupported()?;
        self.check_owner()?;
        let service = format!("{}/{LABEL}", domain()?);
        self.run(&["bootout", &service])?;
        self.run(&["disable", &service])
    }

    /// Unloads the agent if it is loaded and deletes it, unless it is another brain's.
    pub fn uninstall(&self) -> io::Result<LoginItem> {
        unsupported()?;
        let path = self.home.join(agent());
        if !path.try_exists()? {
            return Ok(LoginItem::Absent);
        }
        // Without a `BRAIN_HOME` a `start` may take the item back, but removal leaves one
        // written for another brain. The key alone is looked for, so a property list laid out
        // again is still another's.
        let theirs = self.anothers()?
            || (self.brain_home.is_none() && std::fs::read_to_string(&path)?.contains(HOME_KEY));
        if theirs {
            return Ok(LoginItem::Anothers);
        }
        let service = format!("{}/{LABEL}", domain()?);
        // One label a person, so what is loaded may be the login item of another home.
        let loaded = Command::new(&self.program)
            .args(["print", &service])
            .output()?;
        if loaded.status.success() {
            let said = String::from_utf8_lossy(&loaded.stdout);
            let other = said
                .lines()
                .find_map(|line| line.trim().strip_prefix("path = "))
                .map(PathBuf::from)
                .filter(|other| {
                    other.exists() && other.canonicalize().ok() != path.canonicalize().ok()
                });
            if let Some(other) = other {
                crate::fs::remove(&path)?;
                return Ok(LoginItem::LoadedElsewhere(other));
            }
            self.run(&["bootout", &service])?;
        } else if loaded.status.code() != Some(NOT_LOADED) {
            // It may be loaded, and the property list is how a later run finds it.
            return Ok(LoginItem::Unasked(failed(&["print", &service], &loaded)));
        }
        crate::fs::remove(&path)?;
        Ok(LoginItem::Removed)
    }

    /// Restarts the agent when this home has a login item and one is loaded; `Ok(false)` when
    /// either is missing, or on a system without agents. launchd knows the agent by its label
    /// alone, so a brain in a home with no login item of its own would otherwise restart the
    /// person's daemon.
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
            Err(failed(args, &out))
        }
    }
}

fn failed(args: &[&str], out: &Output) -> io::Error {
    io::Error::other(format!(
        "launchctl {}: {}",
        args.join(" "),
        String::from_utf8_lossy(&out.stderr).trim()
    ))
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

#[cfg(target_os = "macos")]
fn domain() -> io::Result<String> {
    Ok(format!("gui/{}", rustix::process::getuid().as_raw()))
}

#[cfg(not(target_os = "macos"))]
fn domain() -> io::Result<String> {
    unsupported().map(|()| String::new())
}
