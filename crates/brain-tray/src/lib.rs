//! brain's tray: holds `tray.lock` while the icon shows, and does nothing but run `brain`
//! commands, so each action has one implementation. The daemon records only while the lock is
//! held.

mod menu;

use std::path::Path;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use brain_platform::fs::Lock;
use brain_platform::gui::{App, Entry, Step};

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

/// Takes the lock before anything touches a display, and holds it for as long as `ui` runs.
pub fn start(
    lock: &Path,
    host: impl Fn() -> bool,
    ui: impl FnOnce() -> anyhow::Result<Ended>,
) -> anyhow::Result<Ended> {
    let Some(_held) = Lock::try_acquire(lock)? else {
        return Ok(Ended::Another);
    };
    if !host() {
        return Ok(Ended::NoHost);
    }
    ui()
}

enum Update {
    Menu(Vec<Entry>),
    Quit,
}

/// The running icon. Commands run on their own thread, since one may wait for a person.
pub struct Tray {
    clicks: Sender<Vec<String>>,
    updates: Receiver<Update>,
    host: Box<dyn Fn() -> bool>,
    host_every: Duration,
    host_seen: Instant,
    shown: Vec<Entry>,
    ended: Ended,
}

impl Tray {
    pub fn new<B: Brain + 'static>(
        mut controller: Controller<B>,
        host: impl Fn() -> bool + 'static,
        host_every: Duration,
    ) -> Tray {
        let shown = controller.menu();
        let (clicks, clicked) = mpsc::channel::<Vec<String>>();
        let (send, updates) = mpsc::channel();
        std::thread::spawn(move || {
            loop {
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
                if send.send(Update::Menu(controller.menu())).is_err() {
                    return;
                }
            }
        });
        Tray {
            clicks,
            updates,
            host: Box::new(host),
            host_every,
            host_seen: Instant::now(),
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
        if self.host_seen.elapsed() >= self.host_every {
            self.host_seen = Instant::now();
            if !(self.host)() {
                self.ended = Ended::NoHost;
                return Step::Quit;
            }
        }
        match self.updates.try_recv() {
            Ok(Update::Menu(menu)) if menu != self.shown => {
                self.shown = menu.clone();
                Step::Show(menu)
            }
            Ok(Update::Quit) => Step::Quit,
            _ => Step::Stay,
        }
    }

    fn clicked(&mut self, args: &[String]) {
        // The thread is gone only once it has said to quit.
        let _ = self.clicks.send(args.to_vec());
    }
}
