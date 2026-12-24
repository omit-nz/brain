//! launchd agents.

use std::io;
use std::path::{Path, PathBuf};

use super::{Item, Service, xml};

pub const LABEL: &str = "nz.omit.brain";

/// What precedes `BRAIN_HOME` in the property list.
pub(super) const HOME_KEY: &str = "<key>BRAIN_HOME</key>\n    <string>";

/// The item's property list: runs `exe` (`exe daemon` for the daemon) at login and again after a
/// crash, never after a clean exit, with its output in `log`.
pub fn plist(item: Item, exe: &Path, log: &Path, brain_home: Option<&Path>) -> String {
    let (label, args, process) = match item {
        Item::Daemon => (label(item), "\n    <string>daemon</string>", "Background"),
        Item::Tray => (label(item), "", "Interactive"),
    };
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
  <string>{label}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{exe}</string>{args}
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <dict>
    <key>SuccessfulExit</key>
    <false/>
  </dict>
  <key>ProcessType</key>
  <string>{process}</string>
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

fn label(item: Item) -> String {
    match item {
        Item::Daemon => LABEL.to_string(),
        Item::Tray => format!("{LABEL}.tray"),
    }
}

pub(super) fn rel(item: Item) -> PathBuf {
    Path::new("Library/LaunchAgents").join(format!("{}.plist", label(item)))
}

pub(super) fn load(service: &Service, item: Item) -> io::Result<()> {
    let domain = domain()?;
    let target = format!("{domain}/{}", label(item));
    service.run(&["enable", &target])?;
    let _ = service.run(&["bootout", &target]);
    service
        .run(&["bootstrap", &domain, &service.file(item).to_string_lossy()])
        .map_err(|e| {
            let next = item.said(
                "run `brain start` in a new Terminal window",
                "it cannot be started from there",
            );
            io::Error::other(format!(
                "{e}. If this ran outside your desktop login (a background or SSH session, or one started before you last logged in), {next}"
            ))
        })
}

pub(super) fn unload(service: &Service, item: Item) -> io::Result<()> {
    let target = format!("{}/{}", domain()?, label(item));
    service.run(&["bootout", &target])?;
    service.run(&["disable", &target])
}

pub(super) fn restart(service: &Service, item: Item) -> io::Result<bool> {
    let target = format!("{}/{}", domain()?, label(item));
    let loaded = service.output(&["print", &target])?;
    if !loaded.status.success() {
        return Ok(false);
    }
    // An agent that ended stays loaded. A daemon the person stopped does not, so one that is
    // loaded is wanted; a tray the person quit does, and stays quit.
    if item == Item::Tray && state(&loaded.stdout, &target)? != "running" {
        return Ok(false);
    }
    service.run(&["kickstart", "-k", &target])?;
    Ok(true)
}

/// The agent's own state in what `print` says of it, one tab in; the groups it is in have their
/// own, further in. `print` promises no layout, so one without it is not read as a tray quit.
fn state(printed: &[u8], target: &str) -> io::Result<String> {
    String::from_utf8_lossy(printed)
        .lines()
        .find_map(|line| line.strip_prefix("\tstate = "))
        .map(str::to_owned)
        .ok_or_else(|| io::Error::other(format!("launchctl print {target} gave no state")))
}

#[cfg(target_os = "macos")]
fn domain() -> io::Result<String> {
    Ok(format!("gui/{}", rustix::process::getuid().as_raw()))
}

#[cfg(not(target_os = "macos"))]
fn domain() -> io::Result<String> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}
