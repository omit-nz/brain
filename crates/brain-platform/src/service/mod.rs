//! brain's two login items: launchd agents on macOS and `systemd --user` units on Linux. Each
//! item's definition is a file under the person's home, so whose it is reads one way on both.
//! Windows has none yet.

use std::ffi::OsString;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use crate::fs::{Privacy, create_dir_private, remove, write_atomic};

mod launchd;
mod systemd;

pub use launchd::{LABEL, plist};
pub use systemd::unit;

/// Whether this system runs brain as a login item.
pub const SUPPORTED: bool = cfg!(any(target_os = "macos", target_os = "linux"));

/// What a "not installed" message tells a person to do: the signed package on macOS, the system's
/// install script where there is no package yet.
pub const HOW_TO_INSTALL: &str = if cfg!(target_os = "macos") {
    "install brain from brain.pkg"
} else if cfg!(windows) {
    "install brain with scripts/install.ps1"
} else {
    "install brain with scripts/install.sh"
};

/// What a message tells a person to do to get the daemon running here.
pub const HOW_TO_START: &str = if SUPPORTED {
    "run brain start"
} else {
    "run brain daemon in a terminal"
};

/// What a login item runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Daemon,
    /// The screen indicator, a second item of its own.
    Tray,
}

impl Item {
    /// `daemon` where a message on the item may name a command, else `tray`: no command starts the
    /// tray.
    fn said(self, daemon: &'static str, tray: &'static str) -> &'static str {
        match self {
            Item::Daemon => daemon,
            Item::Tray => tray,
        }
    }
}

/// Where each system keeps an item and how the text of one names its `BRAIN_HOME`.
#[derive(Clone, Copy)]
enum Os {
    Launchd,
    Systemd,
}

/// Where `SUPPORTED` is not, the calls that would act on this refuse or do nothing first.
const OS: Os = if cfg!(target_os = "macos") {
    Os::Launchd
} else {
    Os::Systemd
};

fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The system's own tool, or the stub a debug build is handed in its place.
pub fn tool() -> PathBuf {
    match OS {
        // Read in release builds too, as it always has been.
        Os::Launchd => std::env::var_os("BRAIN_LAUNCHCTL")
            .map_or_else(|| PathBuf::from("/bin/launchctl"), PathBuf::from),
        Os::Systemd => {
            #[cfg(debug_assertions)]
            if let Some(stub) = std::env::var_os("BRAIN_SYSTEMCTL") {
                return stub.into();
            }
            systemd::systemctl(Path::is_file)
        }
    }
}

/// What to say of where the daemon's output goes, after "brain's daemon is running".
pub fn log_said(log: &Path) -> String {
    match OS {
        Os::Launchd => format!("; its log is {}", log.display()),
        Os::Systemd => "; its log is in `journalctl --user -u brain`".into(),
    }
}

/// The person's login items and the tool that loads them, named by the paths the caller passes,
/// so a test can hand it a stub.
pub struct Service {
    pub program: PathBuf,
    pub home: PathBuf,
    /// The `BRAIN_HOME` this brain runs under, if any.
    pub brain_home: Option<PathBuf>,
    /// The XDG folder variables this brain runs under, by name, for its unit to carry.
    pub xdg: Vec<(&'static str, OsString)>,
}

impl Service {
    /// Writes the item and loads it, replacing any loaded before, and lets it start at every
    /// login again. One that cannot be loaded leaves the item's file as it was, and on Linux a
    /// stopped item stopped.
    pub fn start(&self, item: Item, exe: &Path, log: &Path) -> io::Result<()> {
        unsupported()?;
        self.check_owner(item)?;
        if let Os::Systemd = OS {
            systemd::user_bus(self, item)?;
        }
        let brain_home = self.brain_home.as_deref();
        let bytes = match OS {
            Os::Launchd => {
                create_dir_private(&self.home.join("Library/Logs/brain"))?;
                plist(item, exe, log, brain_home).into_bytes()
            }
            Os::Systemd => unit(item, exe, brain_home, &self.xdg)?.into_bytes(),
        };
        let (root, rel) = self.place(item);
        if !root.is_dir() {
            create_dir_private(&root)?;
        }
        let before = self.read(item)?;
        let enabled = matches!(OS, Os::Systemd) && before.is_some() && systemd::enabled(self, item);
        write_atomic(&root, &rel, &bytes, Privacy::Normal)?;
        let loaded = match OS {
            Os::Launchd => launchd::load(self, item),
            Os::Systemd => systemd::load(self, item),
        };
        if loaded.is_err() {
            // The load's failure is the one to say, so what undoing meets is not.
            let _ = self.put_back(item, before.as_deref(), enabled);
        }
        loaded
    }

    /// Undoes what a `start` that could not load wrote. Left, a new file would read as an
    /// installed item. A unit that did not start at login before must not after.
    fn put_back(&self, item: Item, before: Option<&[u8]>, enabled: bool) -> io::Result<()> {
        let (root, rel) = self.place(item);
        if matches!(OS, Os::Systemd) && !enabled {
            systemd::disable(self, item);
        }
        match before {
            Some(before) => write_atomic(&root, &rel, before, Privacy::Normal)?,
            None => remove(&root.join(rel))?,
        }
        match OS {
            Os::Launchd => Ok(()),
            Os::Systemd => systemd::reload(self),
        }
    }

    /// Stops the item and keeps it from starting at the next login. Its file stays.
    pub fn stop(&self, item: Item) -> io::Result<()> {
        unsupported()?;
        self.check_owner(item)?;
        match OS {
            Os::Launchd => launchd::unload(self, item),
            Os::Systemd => systemd::unload(self, item),
        }
    }

    /// Restarts the item when this home has it and it is loaded; `Ok(false)` when either is
    /// missing, or on a system without login items. The system knows an item by its name alone,
    /// so a brain in a home with no item of its own would otherwise restart the person's.
    pub fn restart_if_loaded(&self, item: Item) -> io::Result<bool> {
        if !SUPPORTED || !self.file(item).try_exists()? {
            return Ok(false);
        }
        self.check_owner(item)?;
        let restarted = match OS {
            Os::Launchd => launchd::restart(self, item),
            Os::Systemd => systemd::restart(self, item),
        };
        let next = item.said("`brain start` tries again", "it starts at the next login");
        restarted.map_err(|e| io::Error::other(format!("{e}; {next}")))
    }

    /// The folder the item's definition is written under, and its path inside it.
    fn place(&self, item: Item) -> (PathBuf, PathBuf) {
        match OS {
            Os::Launchd => (self.home.clone(), launchd::rel(item)),
            // Not `XDG_CONFIG_HOME`: the user manager reads its own, which this process cannot see,
            // and `enable` says so when a unit is not where it looks.
            Os::Systemd => (self.home.join(".config"), systemd::rel(item)),
        }
    }

    fn file(&self, item: Item) -> PathBuf {
        let (root, rel) = self.place(item);
        root.join(rel)
    }

    /// The item's definition, or `None` where there is none. One that cannot be read is an
    /// error, never taken for none.
    fn read(&self, item: Item) -> io::Result<Option<Vec<u8>>> {
        let path = self.file(item);
        match std::fs::read(&path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io::Error::new(e.kind(), format!("{}: {e}", path.display()))),
        }
    }

    /// Refuses a brain run under `BRAIN_HOME` the login item of another: there is one per person,
    /// so a scratch brain would otherwise become what starts at their next login. Their own brain,
    /// with no `BRAIN_HOME`, may always take it back.
    fn check_owner(&self, item: Item) -> io::Result<()> {
        let Some(brain_home) = &self.brain_home else {
            return Ok(());
        };
        let Some(found) = self.read(item)? else {
            return Ok(());
        };
        let found = String::from_utf8_lossy(&found);
        let text = brain_home.to_string_lossy();
        let (before, after, mine) = match OS {
            Os::Launchd => (launchd::HOME_KEY, "</string>", xml(&text)),
            Os::Systemd => (systemd::HOME_LINE, "\"\n", systemd::quoted(&text)),
        };
        let theirs = found
            .split_once(before)
            .and_then(|(_, rest)| rest.split_once(after));
        // As paths, so a trailing slash or `.` is the same brain.
        if theirs.is_some_and(|(theirs, _)| Path::new(theirs) == Path::new(&mine)) {
            Ok(())
        } else {
            let instead = item.said("; run `brain daemon` in a terminal for this one", "");
            Err(io::Error::other(format!(
                "the login item {} belongs to another brain, so it is left as it is{instead}",
                self.file(item).display()
            )))
        }
    }

    fn output(&self, args: &[&str]) -> io::Result<Output> {
        Command::new(&self.program).args(args).output()
    }

    fn run(&self, args: &[&str]) -> io::Result<()> {
        self.checked(args, self.output(args)?).map(drop)
    }

    /// `out`, what the call of `args` came back with, or what it said as it failed.
    fn checked(&self, args: &[&str], out: Output) -> io::Result<Output> {
        if out.status.success() {
            Ok(out)
        } else {
            let name = self.program.file_stem().unwrap_or_default();
            Err(io::Error::other(format!(
                "{} {}: {}",
                name.to_string_lossy(),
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
            "the daemon runs as a service on macOS and Linux only in this release",
        ))
    }
}
