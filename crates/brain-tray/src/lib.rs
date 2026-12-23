//! brain's tray: holds `tray.lock` while the icon shows, and does nothing but run `brain`
//! commands, so each action has one implementation. The daemon records only while the lock is
//! held.

mod installed;
mod menu;

use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

use brain_platform::fs::Lock;
use brain_platform::gui::{App, Entry, Step};

pub use installed::{Installed, LIMIT, trailing};
pub use menu::Controller;

/// How often the menu is read again when nobody clicked.
const REFRESH: Duration = Duration::from_secs(10);

/// The `brain` the menu runs.
pub trait Brain: Send + Sync {
    /// What the command printed, or `None` when it failed.
    fn run(&self, args: &[String]) -> Option<String>;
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
    /// The menu, and the click that ran before it was read, or no words.
    Menu(Vec<Entry>, Arc<[String]>),
    Quit(Ended),
}

/// The running icon. Each command runs on its own thread, since one may wait for a person, and the
/// menu and the host are asked for on others, so none holds up the icon or another click.
pub struct Tray {
    run: Box<dyn Fn(Arc<[String]>)>,
    /// The clicks whose own menu has not been taken, and whose line every menu since offers.
    running: Vec<Arc<[String]>>,
    updates: Receiver<Update>,
    /// Dropped with the tray, which ends the host's thread.
    _watching: Sender<()>,
    shown: Vec<Entry>,
    ended: Ended,
}

impl Tray {
    pub fn new<B: Brain + 'static>(
        controller: Controller<B>,
        host: impl Fn() -> bool + Send + 'static,
        host_every: Duration,
    ) -> Tray {
        // The icon shows at once: the lock is already held, and a command may be slow.
        let shown = controller.unread();
        let (send, updates) = mpsc::channel();
        let (watching, dropped) = mpsc::channel::<()>();
        let lost = send.clone();
        std::thread::spawn(move || {
            while dropped.recv_timeout(host_every) == Err(RecvTimeoutError::Timeout) {
                if !host() {
                    let _ = lost.send(Update::Quit(Ended::NoHost));
                    return;
                }
            }
        });
        let controller = Arc::new(controller);
        let (done, finished) = mpsc::channel();
        let (reader, quit) = (controller.clone(), send.clone());
        std::thread::spawn(move || {
            let mut ran = Arc::default();
            loop {
                if send.send(Update::Menu(reader.menu(), ran)).is_err() {
                    return;
                }
                ran = match finished.recv_timeout(REFRESH) {
                    Err(RecvTimeoutError::Disconnected) => return,
                    args => args.unwrap_or_default(),
                };
            }
        });
        let run = move |args: Arc<[String]>| {
            let (controller, done, quit) = (controller.clone(), done.clone(), quit.clone());
            std::thread::spawn(move || {
                if controller.click(&args) {
                    let _ = quit.send(Update::Quit(Ended::Quit));
                }
                let _ = done.send(args);
            });
        };
        Tray {
            run: Box::new(run),
            running: Vec::new(),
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
            Ok(Update::Menu(menu, ran)) => {
                self.running
                    .retain(|line| !Arc::ptr_eq(line, &ran) && menu::offers(&menu, line));
                if menu == self.shown {
                    return Step::Stay;
                }
                self.shown = menu.clone();
                Step::Show(menu)
            }
            Ok(Update::Quit(ended)) => {
                self.ended = ended;
                Step::Quit
            }
            _ => Step::Stay,
        }
    }

    fn clicked(&mut self, args: &[String]) {
        // The system flips a check mark on the click, whether or not the command then works.
        self.shown.clear();
        // A line offered ever since it was clicked is impatience when clicked again, not a second
        // wish. A delete again covers the time since the first.
        if args.iter().any(|a| a == "forget") || !self.running.iter().any(|line| **line == *args) {
            let line: Arc<[String]> = args.into();
            self.running.push(line.clone());
            (self.run)(line);
        }
    }
}
