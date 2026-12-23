//! `systemd --user` units. Their output goes to the person's journal.

use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use super::{Item, Service};
use crate::fs::remove;

/// What precedes `BRAIN_HOME` in a unit.
pub(super) const HOME_LINE: &str = "Environment=\"BRAIN_HOME=";

/// A value inside double quotes: `%` starts a specifier and `\` an escape.
pub(super) fn quoted(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%")
}

fn name(item: Item) -> &'static str {
    match item {
        Item::Daemon => "brain.service",
        Item::Tray => "brain-tray.service",
    }
}

pub(super) fn rel(item: Item) -> PathBuf {
    Path::new("systemd/user").join(name(item))
}

/// The unit: starts at login, the tray with the graphical session, and again after a crash.
/// Refuses a path a unit file cannot hold.
pub fn unit(item: Item, exe: &Path, brain_home: Option<&Path>) -> io::Result<String> {
    let held = |path: &Path| match path.to_str() {
        Some(p) if !p.contains(char::is_control) => Ok(quoted(p)),
        _ => Err(io::Error::new(
            ErrorKind::InvalidInput,
            format!("a systemd unit cannot name {}", path.display()),
        )),
    };
    // `$` stays as it is: systemd expands no variable in the program's path.
    let exe = held(exe)?;
    let env = match brain_home {
        Some(h) => format!("{HOME_LINE}{}\"\n", held(h)?),
        None => String::new(),
    };
    let (about, args, part_of, wanted_by) = match item {
        Item::Daemon => ("brain's daemon", " daemon", "", "default.target"),
        Item::Tray => (
            "brain's screen indicator",
            "",
            "PartOf=graphical-session.target\nAfter=graphical-session.target\n",
            "graphical-session.target",
        ),
    };
    Ok(format!(
        "[Unit]\nDescription={about}\n{part_of}\n[Service]\nExecStart=\"{exe}\"{args}\n{env}Restart=on-failure\nRestartSec=10\n\n[Install]\nWantedBy={wanted_by}\n"
    ))
}

/// Refuses, before anything is written, where there is no user bus to load a unit through.
pub(super) fn user_bus(service: &Service) -> io::Result<()> {
    service.run(&["--user", "show-environment"]).map_err(|e| {
        io::Error::other(format!(
            "there is no systemd user session to run brain in, so it was not started; run `brain daemon` in a terminal instead: {e}"
        ))
    })
}

pub(super) fn reload(service: &Service) -> io::Result<()> {
    service.run(&["--user", "daemon-reload"])
}

/// Unlinks and stops a unit that could not be loaded, while its file says where it is linked.
pub(super) fn disable(service: &Service, item: Item) {
    let _ = service.run(&["--user", "disable", "--now", name(item)]);
}

pub(super) fn load(service: &Service, item: Item) -> io::Result<()> {
    reload(service)?;
    service.run(&["--user", "enable", name(item)])?;
    // Starts one that does not run too, so `enable --now` would start it twice.
    service.run(&["--user", "restart", name(item)])
}

pub(super) fn unload(service: &Service, item: Item) -> io::Result<()> {
    let disabled = service.run(&["--user", "disable", "--now", name(item)]);
    if disabled.is_err() {
        if service.file(item).try_exists()? {
            return disabled;
        }
        // Its unit was deleted by hand, and what it started may still be running.
        let _ = service.run(&["--user", "stop", name(item)]);
    }
    remove(&service.file(item))?;
    service.run(&["--user", "daemon-reload"])
}

pub(super) fn restart(service: &Service, item: Item) -> io::Result<bool> {
    // Not `--quiet`: the state it prints tells a crash from a stop.
    let args = ["--user", "is-active", name(item)];
    let asked = service.output(&args)?;
    // 3 is not active and 4 no such unit. Any other failure, as of the user bus, is no answer.
    if let Some(3 | 4) = asked.status.code() {
        // A daemon that waits to be started again after a crash, or that systemd gave up on, is
        // wanted, and the new release may be what mends it.
        let crashed = matches!(asked.stdout.trim_ascii(), b"activating" | b"failed");
        if !(crashed && item == Item::Daemon) {
            return Ok(false);
        }
    } else {
        service.checked(&args, asked)?;
    }
    service.run(&["--user", "daemon-reload"])?;
    service.run(&["--user", "restart", name(item)])?;
    Ok(true)
}
