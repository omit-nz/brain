//! What `brain screen` and `brain tray` reach in this build. The screen store, the probe of the
//! window in front and the tray's login item come with their own tasks (5a, 6a and 7a to 9w,
//! 2a); until each lands, its seam says so and writes nothing.

use anyhow::{Result, anyhow};
use brain::out::terminal;
use brain::screen_cmd::{self, Dialog, Front, Here, LoginItem, Screen, ScreenAction, TrayAction};
use brain_hours::{Directory, Hours};
use brain_platform::dirs::Dirs;
use brain_platform::screen::Frontmost;
use jiff::Timestamp;
use jiff::tz::TimeZone;

const NO_STORE: &str = "screen context's store is not in this build";
const NO_TRAY: &str = "the tray's login item is not in this build";

struct NoProbe;

impl Front for NoProbe {
    fn app(&mut self) -> Option<Frontmost> {
        None
    }

    fn url(&mut self) -> Option<String> {
        None
    }

    fn readable(&mut self) -> Result<bool> {
        Ok(false)
    }
}

struct NoTray;

impl LoginItem for NoTray {
    fn registered(&self) -> Result<bool> {
        Ok(false)
    }

    fn start(&self) -> Result<()> {
        Err(anyhow!(NO_TRAY))
    }

    fn stop(&self) -> Result<()> {
        Err(anyhow!(NO_TRAY))
    }
}

pub fn screen(dirs: &Dirs, action: ScreenAction, now: Timestamp) -> Result<String> {
    let store = || -> Result<Box<dyn Screen>> { Err(anyhow!(NO_STORE)) };
    let directory = || -> Result<Directory> { Hours::open(&dirs.data)?.directory() };
    screen_cmd::screen(
        action,
        &mut Here {
            ready: screen_cmd::ready(),
            screen: &store,
            front: &mut NoProbe,
            tray: &NoTray,
            asker: &Dialog,
            directory: &directory,
            now: now.to_zoned(TimeZone::system()),
        },
    )
}

pub fn tray(action: TrayAction) -> Result<String> {
    screen_cmd::tray(action, &NoTray, screen_cmd::ready())
}

/// The tray's item beside the daemon's: registered and started at `brain start`, started again at
/// an update only where it is registered, so a hidden tray stays hidden. Said on standard error,
/// since the MCP server's standard output is its protocol.
pub fn tray_with_brain(update: bool) {
    let ready = screen_cmd::ready();
    let done = if update {
        screen_cmd::restart_with_brain(&NoTray, ready)
    } else {
        screen_cmd::start_with_brain(&NoTray, ready)
    };
    if let Err(e) = done {
        eprintln!("{}", terminal(&format!("the tray did not start: {e:#}")));
    }
}
