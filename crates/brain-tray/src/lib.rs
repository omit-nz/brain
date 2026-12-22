//! brain's tray: holds `tray.lock` while the icon shows, and does nothing but run `brain`
//! commands, so each action has one implementation. The daemon records only while the lock is
//! held.

mod installed;
mod menu;

use std::path::Path;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

use brain_platform::fs::Lock;
use brain_platform::gui::{App, Entry, Step};

pub use installed::{Installed, LIMIT};
pub use menu::Controller;

/// How often the menu is read again when nobody clicked.
const REFRESH: Duration = Duration::from_secs(10);

/// The `brain` the menu runs, and the one question the tray asks itself.
pub trait Brain: Send {
    /// What the command printed, or `None` when it failed.
    fn run(&self, args: &[String]) -> Option<String>;
    /// Whether to delete what was recorded as screen context is turned off.
    fn delete_too(&self) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// Another tray holds the lock.
    Another,
    /// There is nowhere to show the icon, so nothing may be recorded.
    NoHost,
    /// The person hid or removed it.
    Quit,
}

/// Asks for a tray host with the lock still free, so nothing records before there can be an icon,
/// then holds the lock for as long as `ui` runs.
pub fn start(
    lock: &Path,
    host: impl Fn() -> bool,
    ui: impl FnOnce() -> anyhow::Result<Ended>,
) -> anyhow::Result<Ended> {
    if Lock::is_held(lock) {
        return Ok(Ended::Another);
    }
    if !host() {
        return Ok(Ended::NoHost);
    }
    let Some(_held) = Lock::try_acquire(lock)? else {
        return Ok(Ended::Another);
    };
    ui()
}

enum Update {
    Menu(Vec<Entry>),
    Quit,
    NoHost,
}

/// The running icon. Commands run on their own thread, since one may wait for a person, and the
/// host is asked for on another, so neither holds up the icon.
pub struct Tray {
    clicks: Sender<Vec<String>>,
    updates: Receiver<Update>,
    /// Dropped with the tray, which ends the host's thread.
    _watching: Sender<()>,
    shown: Vec<Entry>,
    ended: Ended,
}

impl Tray {
    pub fn new<B: Brain + 'static>(
        mut controller: Controller<B>,
        host: impl Fn() -> bool + Send + 'static,
        host_every: Duration,
    ) -> Tray {
        // The icon shows at once: the lock is already held, and a command may be slow.
        let shown = controller.unread();
        let (clicks, clicked) = mpsc::channel::<Vec<String>>();
        let (send, updates) = mpsc::channel();
        let (watching, dropped) = mpsc::channel::<()>();
        let lost = send.clone();
        std::thread::spawn(move || {
            while dropped.recv_timeout(host_every) == Err(RecvTimeoutError::Timeout) {
                if !host() {
                    let _ = lost.send(Update::NoHost);
                    return;
                }
            }
        });
        std::thread::spawn(move || {
            loop {
                if send.send(Update::Menu(controller.menu())).is_err() {
                    return;
                }
                match clicked.recv_timeout(REFRESH) {
                    Ok(args) => {
                        if controller.click(&args) {
                            let _ = send.send(Update::Quit);
                            return;
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        });
        Tray {
            clicks,
            updates,
            _watching: watching,
            shown,
            ended: Ended::Quit,
        }
    }

    pub fn menu(&self) -> &[Entry] {
        &self.shown
    }

    /// Why the last tick said to quit.
    pub fn ended(&self) -> Ended {
        self.ended
    }
}

impl App for Tray {
    fn tick(&mut self) -> Step {
        match self.updates.try_recv() {
            Ok(Update::Menu(menu)) if menu != self.shown => {
                self.shown = menu.clone();
                Step::Show(menu)
            }
            Ok(Update::Quit) => Step::Quit,
            Ok(Update::NoHost) => {
                self.ended = Ended::NoHost;
                Step::Quit
            }
            _ => Step::Stay,
        }
    }

    fn clicked(&mut self, args: &[String]) {
        // The thread is gone only once it has said to quit.
        let _ = self.clicks.send(args.to_vec());
    }
}
