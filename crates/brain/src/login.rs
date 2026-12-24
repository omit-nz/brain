//! brain's login items as the commands use them.

use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::Context;
use brain_note::Vault;
use brain_platform::clock::{Clock, SystemClock};
use brain_platform::dirs::Dirs;
use brain_platform::fs::Lock;
use brain_platform::service::{self, Item, Service};

use crate::config::Config;
use crate::daemon::{self, writer_lock};
use crate::offer;
use crate::out::terminal;
use brain::update;

fn items() -> anyhow::Result<Service> {
    Ok(Service {
        program: service::tool(),
        home: std::env::home_dir().context("no home folder for the login item")?,
        brain_home: std::env::var_os("BRAIN_HOME").map(PathBuf::from),
        xdg: ["XDG_CONFIG_HOME", "XDG_DATA_HOME"]
            .into_iter()
            .filter_map(|name| Some((name, std::env::var_os(name)?)))
            .collect(),
    })
}

/// Loads the daemon as a login item, once everything it needs is in place, so the system is never
/// handed a daemon that exits at once and restarts over and over. Returns its log and prints
/// nothing, for the caller to say: the MCP server's standard output is its protocol.
pub(crate) fn start(dirs: &Dirs) -> anyhow::Result<PathBuf> {
    anyhow::ensure!(
        service::SUPPORTED,
        "brain start runs the daemon as a login item, which is macOS and Linux only in this release; run `brain daemon` in a terminal instead"
    );
    let exe = update::install_dir(&dirs.bin).join(update::exe_name());
    anyhow::ensure!(
        exe.is_file(),
        "no install at {}; {} first",
        exe.display(),
        service::HOW_TO_INSTALL
    );
    let config = Config::load(dirs)?;
    // The daemon's first step, taken here so a failure is said now; a writer already running
    // has taken it.
    if let Some(_lock) = Lock::try_acquire(&writer_lock(dirs))? {
        daemon::writer_index(dirs, &Vault::open(&config.vault)?, SystemClock.now())?;
    }
    let items = items()?;
    let log = items.home.join("Library/Logs/brain/daemon.log");
    items.start(Item::Daemon, &exe, &log)?;
    offer::updating_started(&dirs.data);
    Ok(log)
}

pub(crate) fn started(log: &Path) -> String {
    format!(
        "brain's daemon is running and starts at every login{}",
        service::log_said(log)
    )
}

pub(crate) fn stop() -> anyhow::Result<()> {
    Ok(items()?.stop(Item::Daemon)?)
}

/// The installed brain starts its own daemon; a build run from anywhere else leaves it to the
/// person, so a dev build never registers a login item.
pub(crate) fn start_daemon(dirs: &Dirs) {
    if service::SUPPORTED && update::runs_from(&update::install_dir(&dirs.bin)) {
        match start(dirs) {
            Ok(log) => println!("{}", terminal(&started(&log))),
            Err(e) => eprintln!(
                "{}",
                terminal(&format!("brain's daemon did not start: {e:#}"))
            ),
        }
    } else {
        println!("To keep the index up to date as notes change, run `brain daemon` in a terminal.");
    }
}

/// After a change to a brain that already had a config: restarts a daemon that is loaded and
/// starts none, so one the person stopped stays stopped. Says whether it restarted one.
pub(crate) fn restart_daemon(dirs: &Dirs) -> bool {
    if !(service::SUPPORTED && update::runs_from(&update::install_dir(&dirs.bin))) {
        start_daemon(dirs);
        return false;
    }
    let restarted = restart(Item::Daemon);
    match &restarted {
        Ok(true) => println!("brain's daemon restarted."),
        Ok(false) => println!(
            "brain's daemon is not running; `brain start` starts it, now and at every login."
        ),
        Err(e) => say_not_restarted("daemon", e),
    }
    restarted.unwrap_or(false)
}

fn restart(item: Item) -> anyhow::Result<bool> {
    Ok(items()?.restart_if_loaded(item)?)
}

fn say_not_restarted(what: &str, e: &anyhow::Error) {
    eprintln!(
        "{}",
        terminal(&format!("brain's {what} did not restart: {e:#}"))
    );
}

/// Restarts each of `which` that is loaded, so none goes on running the release just replaced.
/// Says which in `said`: a command's standard output, the daemon's log.
pub(crate) fn restart_after_update(which: &[Item], mut said: impl Write) {
    for &item in which {
        let what = match item {
            Item::Daemon => "daemon",
            Item::Tray => "tray",
        };
        match restart(item) {
            // The restart is done; a reader gone from `said` changes nothing.
            Ok(true) => drop(writeln!(said, "restarted the {what}")),
            Ok(false) => {}
            Err(e) => say_not_restarted(what, &e),
        }
    }
}
