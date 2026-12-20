//! The daemon as a launchd agent: macOS only in Phase 1. Elsewhere starting and stopping are
//! unsupported, and an update finds no agent to restart.

use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::Command;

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

/// What precedes `BRAIN_HOME` in the property list, written by `plist` and read back by
/// `Launchctl::check_owner`.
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

/// The key that makes macOS charge the login item to Brain.app, for a program inside it, ending
/// where the next key starts.
fn association(program: &Path) -> Option<String> {
    program
        .parent()
        .is_some_and(|d| d.ends_with("Brain.app/Contents/MacOS"))
        .then(|| format!("<key>AssociatedBundleIdentifiers</key>\n  <string>{LABEL}</string>\n  "))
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
    let bundle = association(exe).map_or(String::new(), |key| format!("  {}\n", key.trim_end()));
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

fn agent() -> PathBuf {
    Path::new("Library/LaunchAgents").join(format!("{LABEL}.plist"))
}

/// Points `~/.local/bin/brain` and the login item of `home` at `to`, where each runs `from`, a
/// resolved path; anything that runs something else is left. launchd reads the item again at the
/// next login or `brain start`. `usable` is asked only when something runs `from`, and nothing
/// moves unless it says yes: `Ok(false)`. A step that fails does not keep the other back.
pub fn repoint(
    home: &Path,
    from: &Path,
    to: &Path,
    usable: impl FnOnce() -> bool,
) -> io::Result<bool> {
    let runs_from = |path: &Path| path.canonicalize().is_ok_and(|p| p == from);
    let link = home.join(".local/bin/brain");
    let linked = is_link(&link) && runs_from(&link);
    let rel = agent();
    let item = match std::fs::read_to_string(home.join(&rel)) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        read => read.map(|found| moved_item(&found, to, runs_from)),
    };
    if !linked && matches!(item, Ok(None)) {
        return Ok(true);
    }
    if !usable() {
        return Ok(false);
    }
    let link_moved = if linked { relink(&link, to) } else { Ok(()) };
    if let Some(item) = item? {
        write_atomic(home, &rel, item.as_bytes(), Privacy::Normal)?;
    }
    link_moved.map(|()| true)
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
    if !moved.contains("<key>AssociatedBundleIdentifiers</key>")
        && let Some(key) = association(to)
    {
        let arguments = "<key>ProgramArguments</key>";
        moved = moved.replacen(arguments, &format!("{key}{arguments}"), 1);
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
    pub home: PathBuf,
    /// The `BRAIN_HOME` this brain runs under, if any.
    pub brain_home: Option<PathBuf>,
}

impl Launchctl {
    /// Refuses a brain run under `BRAIN_HOME` the login item of another: there is one per person,
    /// so a scratch brain would otherwise become what starts at their next login. Their own brain,
    /// with no `BRAIN_HOME`, may always take it back.
    fn check_owner(&self) -> io::Result<()> {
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
            Err(io::Error::other(format!(
                "the login item {} belongs to another brain, so it is left as it is; run `brain daemon` in a terminal for this one",
                path.display()
            )))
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

#[cfg(target_os = "macos")]
fn domain() -> io::Result<String> {
    Ok(format!("gui/{}", rustix::process::getuid().as_raw()))
}

#[cfg(not(target_os = "macos"))]
fn domain() -> io::Result<String> {
    unsupported().map(|()| String::new())
}
