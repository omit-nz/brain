//! `systemd --user` units. Their output goes to the person's journal.

use std::ffi::OsString;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use super::{Item, Service};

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

/// Where systems keep `systemctl`: usr-merged ones, those that are not, and NixOS.
const SYSTEMCTL: [&str; 3] = [
    "/usr/bin/systemctl",
    "/bin/systemctl",
    "/run/current-system/sw/bin/systemctl",
];

/// By full path, so no `systemctl` on `PATH` runs in its place: the first that `exists`, or the
/// usual one, whose absence is then what gets said.
pub(super) fn systemctl(exists: impl Fn(&Path) -> bool) -> PathBuf {
    let places = SYSTEMCTL.map(Path::new);
    let found = places.into_iter().find(|place| exists(place));
    found.unwrap_or(places[0]).into()
}

pub(super) fn rel(item: Item) -> PathBuf {
    Path::new("systemd/user").join(name(item))
}

fn wanted_by(item: Item) -> &'static str {
    match item {
        Item::Daemon => "default.target",
        Item::Tray => "graphical-session.target",
    }
}

/// Whether the link `enable` makes to the unit is there. Read from disk, so it needs no user bus.
fn linked(service: &Service, item: Item) -> io::Result<bool> {
    let wants = format!("{}.wants", wanted_by(item));
    let link = service.file(item).with_file_name(wants).join(name(item));
    link.try_exists()
}

/// The unit: starts at login, the tray with the graphical session, and again after a crash.
/// Refuses a path a unit file cannot hold.
pub fn unit(
    item: Item,
    exe: &Path,
    brain_home: Option<&Path>,
    xdg: &[(&str, OsString)],
) -> io::Result<String> {
    let held = |path: &Path| match path.to_str() {
        Some(p) if !p.contains(char::is_control) => Ok(quoted(p)),
        _ => Err(io::Error::new(
            ErrorKind::InvalidInput,
            format!("a systemd unit cannot name {}", path.display()),
        )),
    };
    // `$` stays as it is: systemd expands no variable in the program's path.
    let exe = held(exe)?;
    let mut env = match brain_home {
        Some(h) => format!("{HOME_LINE}{}\"\n", held(h)?),
        None => String::new(),
    };
    // Where brain's folders are without `BRAIN_HOME`, carried whenever set, as `brain connect`
    // carries them. The user manager has none of what only a shell profile sets. Only an absolute
    // one names a folder, to `Dirs::resolve` too.
    for (key, value) in xdg.iter().filter(|(_, v)| Path::new(v).is_absolute()) {
        let value = held(Path::new(value))?;
        env.push_str(&format!("Environment=\"{key}={value}\"\n"));
    }
    let (about, args, part_of) = match item {
        Item::Daemon => ("brain's daemon", " daemon", ""),
        Item::Tray => (
            "brain's screen indicator",
            "",
            "PartOf=graphical-session.target\nAfter=graphical-session.target\n",
        ),
    };
    let wanted_by = wanted_by(item);
    Ok(format!(
        "[Unit]\nDescription={about}\n{part_of}\n[Service]\nExecStart=\"{exe}\"{args}\n{env}Restart=on-failure\nRestartSec=10\n\n[Install]\nWantedBy={wanted_by}\n"
    ))
}

/// Refuses, before anything is written, where there is no user bus to load a unit through.
pub(super) fn user_bus(service: &Service, item: Item) -> io::Result<()> {
    service.run(&["--user", "show-environment"]).map_err(|e| {
        let instead = item.said("; run `brain daemon` in a terminal instead", "");
        io::Error::other(format!(
            "there is no systemd user session to run brain in, so it was not started{instead}: {e}"
        ))
    })
}

pub(super) fn reload(service: &Service) -> io::Result<()> {
    service.run(&["--user", "daemon-reload"])
}

/// Whether the unit starts at login.
pub(super) fn enabled(service: &Service, item: Item) -> bool {
    service.run(&["--user", "is-enabled", name(item)]).is_ok()
}

/// Unlinks and stops a unit that could not be loaded, while its file says where it is linked.
pub(super) fn disable(service: &Service, item: Item) {
    let _ = service.run(&["--user", "disable", "--now", name(item)]);
    reset_failed(service, item);
}

/// A unit that had failed stays `failed` through a stop, which `restart` takes for one that is
/// still wanted. Refused where there is nothing to reset.
fn reset_failed(service: &Service, item: Item) {
    let _ = service.run(&["--user", "reset-failed", name(item)]);
}

pub(super) fn load(service: &Service, item: Item) -> io::Result<()> {
    reload(service)?;
    service.run(&["--user", "enable", name(item)])?;
    // Starts one that does not run too, so `enable --now` would start it twice.
    service.run(&["--user", "restart", name(item)])
}

/// The file stays, as launchd's does: it says whose the login item is. Disabled, it starts at no
/// login.
pub(super) fn unload(service: &Service, item: Item) -> io::Result<()> {
    let disabled = service.run(&["--user", "disable", "--now", name(item)]);
    if disabled.is_err() {
        if service.file(item).try_exists()? {
            return disabled;
        }
        // No unit, though one deleted by hand may have left its process running. Only a stop
        // that works shows there was something to stop.
        service.run(&["--user", "stop", name(item)])?;
    }
    reset_failed(service, item);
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
    } else if !asked.status.success() {
        // No answer, as with no user bus. A unit that `stop` disabled is linked nowhere, so
        // there is nothing to say of it.
        if !linked(service, item)? {
            return Ok(false);
        }
        service.checked(&args, asked)?;
    }
    service.run(&["--user", "daemon-reload"])?;
    service.run(&["--user", "restart", name(item)])?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::systemctl;

    /// A usr-merged system, one that is not, and NixOS.
    #[test]
    fn systemctl_is_taken_from_where_the_system_keeps_it() {
        for kept in [
            "/usr/bin/systemctl",
            "/bin/systemctl",
            "/run/current-system/sw/bin/systemctl",
        ] {
            assert_eq!(systemctl(|p| p == Path::new(kept)), Path::new(kept));
        }
        // With none there the usual one is named, and its absence is what gets said.
        assert_eq!(systemctl(|_| false), Path::new("/usr/bin/systemctl"));
    }
}
