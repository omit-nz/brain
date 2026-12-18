//! brain's two login items, the daemon and the tray: launchd agents on macOS, Task Scheduler
//! tasks on Windows, `systemd --user` units on Linux. Each item's definition is a file under the
//! person's home, so whose item it is reads the same way on all three.

use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use crate::fs::{Privacy, create_dir_private, write_atomic};

mod launchd;
mod schtasks;
mod systemd;

pub use launchd::{LABEL, plist};
pub use schtasks::task_xml;
pub use systemd::unit;

/// Whether this system runs brain as a service.
pub const SUPPORTED: bool = cfg!(any(
    target_os = "macos",
    target_os = "windows",
    target_os = "linux"
));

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

/// What a login item runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Daemon,
    /// The screen indicator, a second item of its own.
    Tray,
}

/// Where each system keeps an item and how the text of one names its `BRAIN_HOME`.
#[derive(Clone, Copy)]
enum Os {
    Launchd,
    Schtasks,
    Systemd,
}

const OS: Os = if cfg!(target_os = "macos") {
    Os::Launchd
} else if cfg!(windows) {
    Os::Schtasks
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
        Os::Schtasks => {
            #[cfg(debug_assertions)]
            if let Some(stub) = std::env::var_os("BRAIN_SCHTASKS") {
                return stub.into();
            }
            // By full path, so no `schtasks.exe` beside brain or on PATH runs in its place.
            let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
            Path::new(&root).join("System32").join("schtasks.exe")
        }
        Os::Systemd => {
            #[cfg(debug_assertions)]
            if let Some(stub) = std::env::var_os("BRAIN_SYSTEMCTL") {
                return stub.into();
            }
            "systemctl".into()
        }
    }
}

/// What to say of where the daemon's output goes, after "brain's daemon is running".
pub fn log_said(log: &Path) -> String {
    match OS {
        Os::Launchd => format!("; its log is {}", log.display()),
        Os::Systemd => "; its log is in `journalctl --user -u brain`".into(),
        Os::Schtasks => String::new(),
    }
}

/// The person's login items and the tool that loads them, named by the paths the caller passes,
/// so a test can hand it a stub.
pub struct Service {
    pub program: PathBuf,
    pub home: PathBuf,
    /// The `BRAIN_HOME` this brain runs under, if any.
    pub brain_home: Option<PathBuf>,
}

impl Service {
    /// Writes the item and loads it, replacing any loaded before, and lets it start at every
    /// login again.
    pub fn start(&self, item: Item, exe: &Path, log: &Path) -> io::Result<()> {
        unsupported()?;
        self.check_owner(item)?;
        if let Os::Systemd = OS {
            systemd::user_bus(self)?;
        }
        let brain_home = self.brain_home.as_deref();
        let bytes = match OS {
            Os::Launchd => {
                create_dir_private(&self.home.join("Library/Logs/brain"))?;
                plist(item, exe, log, brain_home).into_bytes()
            }
            Os::Schtasks => schtasks::encode(&task_xml(item, exe, &schtasks::user(), brain_home)),
            Os::Systemd => unit(item, exe, brain_home)?.into_bytes(),
        };
        let (root, rel) = self.place(item);
        if !root.is_dir() {
            create_dir_private(&root)?;
        }
        write_atomic(&root, &rel, &bytes, Privacy::Normal)?;
        match OS {
            Os::Launchd => launchd::load(self, item),
            Os::Schtasks => schtasks::load(self, item),
            Os::Systemd => systemd::load(self, item),
        }
    }

    /// Stops the item and keeps it from starting at the next login.
    pub fn stop(&self, item: Item) -> io::Result<()> {
        unsupported()?;
        self.check_owner(item)?;
        match OS {
            Os::Launchd => launchd::unload(self, item),
            Os::Schtasks => schtasks::unload(self, item),
            Os::Systemd => systemd::unload(self, item),
        }
    }

    /// Restarts the item when this home has it and it is loaded; `Ok(false)` when either is
    /// missing. The system knows an item by its name alone, so a brain in a home with no item of
    /// its own would otherwise restart the person's.
    pub fn restart_if_loaded(&self, item: Item) -> io::Result<bool> {
        if !self.has(item)? {
            return Ok(false);
        }
        let restarted = match OS {
            Os::Launchd => launchd::restart(self, item),
            Os::Schtasks => schtasks::restart(self, item),
            Os::Systemd => systemd::restart(self, item),
        };
        restarted.map_err(|e| io::Error::other(format!("{e}; `brain start` tries again")))
    }

    /// Ends the item's process before an update moves the install: Windows will not move a
    /// folder a program runs from. `restart_if_loaded` starts it again.
    pub fn end_for_update(&self, item: Item) -> io::Result<()> {
        if let Os::Schtasks = OS
            && self.has(item)?
        {
            schtasks::end(self, item)?;
        }
        Ok(())
    }

    /// Whether this home has the item, refusing one that is another brain's.
    fn has(&self, item: Item) -> io::Result<bool> {
        let (root, rel) = self.place(item);
        if !SUPPORTED || !root.join(rel).try_exists()? {
            return Ok(false);
        }
        self.check_owner(item)?;
        Ok(true)
    }

    /// The folder the item's definition is written under, and its path inside it.
    fn place(&self, item: Item) -> (PathBuf, PathBuf) {
        match OS {
            Os::Launchd => (self.home.clone(), launchd::rel(item)),
            Os::Schtasks => (self.home.clone(), schtasks::rel(item)),
            // Not `XDG_CONFIG_HOME`: the user manager reads its own, which this process cannot see,
            // and `enable` says so when a unit is not where it looks.
            Os::Systemd => (self.home.join(".config"), systemd::rel(item)),
        }
    }

    fn file(&self, item: Item) -> PathBuf {
        let (root, rel) = self.place(item);
        root.join(rel)
    }

    /// Refuses a brain run under `BRAIN_HOME` the login item of another: there is one per person,
    /// so a scratch brain would otherwise become what starts at their next login. Their own brain,
    /// with no `BRAIN_HOME`, may always take it back.
    fn check_owner(&self, item: Item) -> io::Result<()> {
        let Some(brain_home) = &self.brain_home else {
            return Ok(());
        };
        let path = self.file(item);
        let found = match std::fs::read(&path) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            read => {
                read.map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))?
            }
        };
        let found = schtasks::decode(&found);
        let text = brain_home.to_string_lossy();
        let (before, after, mine) = match OS {
            Os::Launchd => (launchd::HOME_KEY, "</string>", xml(&text)),
            Os::Schtasks => (schtasks::HOME_ARG, "\"", schtasks::home(&text)),
            Os::Systemd => (systemd::HOME_LINE, "\"\n", systemd::quoted(&text)),
        };
        let theirs = found
            .split_once(before)
            .and_then(|(_, rest)| rest.split_once(after));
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

    fn output(&self, args: &[&str]) -> io::Result<Output> {
        Command::new(&self.program).args(args).output()
    }

    fn run(&self, args: &[&str]) -> io::Result<()> {
        let out = self.output(args)?;
        if out.status.success() {
            Ok(())
        } else {
            let name = match OS {
                Os::Launchd => "launchctl",
                Os::Schtasks => "schtasks",
                Os::Systemd => "systemctl",
            };
            Err(io::Error::other(format!(
                "{name} {}: {}",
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
            "brain runs as a service on macOS, Windows and Linux only",
        ))
    }
}
