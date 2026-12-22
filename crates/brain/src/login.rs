//! brain's login items as the commands use them.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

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
    })
}

/// Loads the daemon as a login item, once everything it needs is in place, so the system is never
/// handed a daemon that exits at once and restarts over and over. Returns its log and prints
/// nothing, for the caller to say: the MCP server's standard output is its protocol.
pub(crate) fn start(dirs: &Dirs) -> anyhow::Result<PathBuf> {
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
    if update::runs_from(&update::install_dir(&dirs.bin)) {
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
    if !update::runs_from(&update::install_dir(&dirs.bin)) {
        start_daemon(dirs);
        return false;
    }
    let restarted = restart(Item::Daemon, false);
    match &restarted {
        Ok(true) => println!("brain's daemon restarted."),
        Ok(false) => println!(
            "brain's daemon is not running; `brain start` starts it, now and at every login."
        ),
        Err(e) => say_not_restarted("daemon", e),
    }
    restarted.unwrap_or(false)
}

fn restart(item: Item, ended: bool) -> anyhow::Result<bool> {
    Ok(items()?.restart_if_loaded(item, ended)?)
}

fn say_not_restarted(what: &str, e: &anyhow::Error) {
    eprintln!(
        "{}",
        terminal(&format!("brain's {what} did not restart: {e:#}"))
    );
}

/// What an update runs just before its swap, to end each of `which` where a program that runs
/// from the install keeps it from being moved, and the items it ended. A failure is only said: the
/// update then says what stopped it, and an item that was asked to end counts as ended, for it may
/// stop yet.
pub(crate) fn end_for_update(
    which: &'static [Item],
) -> (impl Fn() + Send + Sync + 'static, Receiver<Item>) {
    let (tell, ended) = channel();
    let before = move || {
        for &item in which {
            let end = items().and_then(|items| Ok(items.end_for_update(item)?));
            if let Err(e) = &end {
                eprintln!("{}", terminal(&format!("{e:#}")));
            }
            let asked = |e: anyhow::Error| {
                e.downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::TimedOut)
            };
            if end.unwrap_or_else(asked) {
                let _ = tell.send(item);
            }
        }
    };
    (before, ended)
}

/// Restarts each of `which` that is loaded or that the update `ended`.
pub(crate) fn restart_after_update(which: &[Item], ended: &[Item]) {
    for &item in which {
        let what = match item {
            Item::Daemon => "daemon",
            Item::Tray => "tray",
        };
        match restart(item, ended.contains(&item)) {
            Ok(true) => eprintln!("restarted the {what}"),
            Ok(false) => {}
            Err(e) => say_not_restarted(what, &e),
        }
    }
}
