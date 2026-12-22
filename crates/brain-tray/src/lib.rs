//! brain's tray: holds `tray.lock` while the icon shows, and does nothing but run `brain`
//! commands, so each action has one implementation. The daemon records only while the lock is
//! held.

mod installed;
mod menu;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use brain_platform::fs::Lock;
use brain_platform::gui::{App, Entry, Face, KEYS, Shortcut, Step};

use menu::{MARK, asks, marks, words};

pub use installed::{Installed, LIMIT, trailing};
pub use menu::{Clicked, Controller};

/// How often the menu is read again when nobody clicked.
const REFRESH: Duration = Duration::from_secs(10);
/// How long a tick or a cross stays on the icon.
pub const FLASH: Duration = Duration::from_secs(1);

/// The `brain` the menu runs.
pub trait Brain: Send {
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
    /// The menu, and the line that ran before it was read, or no words.
    Menu(Vec<Entry>, Vec<String>),
    Marked(bool),
    Quit,
    NoHost,
}

/// The running icon. Commands run on their own thread, since one may wait for a person, and the
/// host is asked for on another, so neither holds up the icon.
pub struct Tray {
    clicks: Sender<Vec<String>>,
    /// The lines sent to run whose new menu has not been taken.
    running: Vec<Vec<String>>,
    updates: Receiver<Update>,
    /// The tray's own way to say a mark was refused.
    own: Sender<Update>,
    /// How many commands that wait for the person's answer are queued or running.
    asking: Arc<AtomicUsize>,
    /// Dropped with the tray, which ends the host's thread.
    _watching: Sender<()>,
    shown: Vec<Entry>,
    /// Whether the last menu read can mark, so the shortcut has something to do.
    can_mark: bool,
    /// How asking for the shortcut went, which the menu says.
    shortcut: Option<Shortcut>,
    flash: Duration,
    flashed: Option<Instant>,
    ended: Ended,
}

impl Tray {
    pub fn new<B: Brain + 'static>(
        mut controller: Controller<B>,
        host: impl Fn() -> bool + Send + 'static,
        host_every: Duration,
        flash: Duration,
    ) -> Tray {
        // The icon shows at once: the lock is already held, and a command may be slow.
        let shown = controller.unread();
        let (clicks, clicked) = mpsc::channel::<Vec<String>>();
        let (send, updates) = mpsc::channel();
        let (watching, dropped) = mpsc::channel::<()>();
        let (lost, own) = (send.clone(), send.clone());
        let asking = Arc::new(AtomicUsize::new(0));
        let open = asking.clone();
        std::thread::spawn(move || {
            while dropped.recv_timeout(host_every) == Err(RecvTimeoutError::Timeout) {
                if !host() {
                    let _ = lost.send(Update::NoHost);
                    return;
                }
            }
        });
        std::thread::spawn(move || {
            let mut ran = Vec::new();
            loop {
                let menu = controller.menu();
                if send
                    .send(Update::Menu(menu, std::mem::take(&mut ran)))
                    .is_err()
                {
                    return;
                }
                let args = match clicked.recv_timeout(REFRESH) {
                    Ok(args) => args,
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => return,
                };
                match controller.click(&args) {
                    Clicked::Quit => {
                        let _ = send.send(Update::Quit);
                        return;
                    }
                    Clicked::Marked(recorded) => {
                        let _ = send.send(Update::Marked(recorded));
                    }
                    Clicked::Done => {}
                }
                if asks(&args) {
                    open.fetch_sub(1, Ordering::Relaxed);
                }
                ran = args;
            }
        });
        Tray {
            clicks,
            running: Vec::new(),
            updates,
            own,
            asking,
            _watching: watching,
            shown,
            can_mark: false,
            shortcut: None,
            flash,
            flashed: None,
            ended: Ended::Quit,
        }
    }

    /// `menu` with the shortcut named on the line it runs, or why there is none under the first.
    fn noted(&self, mut menu: Vec<Entry>) -> Vec<Entry> {
        let note = match self.shortcut {
            None => return menu,
            Some(Shortcut::Held) => {
                for entry in &mut menu {
                    if let Entry::Item { label, args } = entry
                        && marks(args)
                    {
                        *label = format!("{label} ({KEYS})");
                    }
                }
                return menu;
            }
            Some(Shortcut::Taken) => format!("Another app holds {KEYS}"),
            Some(Shortcut::Failed) => format!("{KEYS} could not be set up"),
            Some(Shortcut::Skipped) => format!("{KEYS} does not work in this session"),
        };
        menu.insert(1.min(menu.len()), Entry::Text(note));
        menu
    }

    /// Has `args` run, unless they already are. False when a mark was refused.
    fn send(&mut self, args: &[String]) -> bool {
        // The old menu shows until the new one is taken, so its line again is impatience, not a
        // second wish.
        if self.running.iter().any(|running| running == args) {
            return true;
        }
        if asks(args) {
            self.asking.fetch_add(1, Ordering::Relaxed);
        } else if marks(args) && self.asking.load(Ordering::Relaxed) > 0 {
            // Kept until the person has answered, it would be recorded with the wrong time.
            let _ = self.own.send(Update::Marked(false));
            return false;
        }
        self.running.push(args.to_vec());
        // The thread is gone only once it has said to quit.
        let _ = self.clicks.send(args.to_vec());
        true
    }

    /// Why the last tick said to quit.
    pub fn ended(&self) -> Ended {
        self.ended
    }
}

impl App for Tray {
    fn menu(&self) -> &[Entry] {
        &self.shown
    }

    fn wants_shortcut(&self) -> bool {
        self.can_mark
    }

    fn shortcut(&mut self, shortcut: Shortcut) {
        if self.shortcut.is_none() {
            self.shortcut = Some(shortcut);
            let shown = std::mem::take(&mut self.shown);
            self.shown = self.noted(shown);
        }
    }

    fn pressed(&mut self) {
        if self.can_mark {
            self.send(&words(MARK));
        }
    }

    fn tick(&mut self) -> Step {
        if self.flashed.is_some_and(|at| at.elapsed() >= self.flash) {
            self.flashed = None;
            return Step::Face(Face::Ring);
        }
        match self.updates.try_recv() {
            Ok(Update::Menu(menu, ran)) => {
                self.running.retain(|running| *running != ran);
                let mark = |e: &Entry| matches!(e, Entry::Item { args, .. } if marks(args));
                self.can_mark = menu.iter().any(mark);
                if !self.can_mark {
                    self.shortcut = None;
                }
                let menu = self.noted(menu);
                if menu == self.shown {
                    return Step::Stay;
                }
                self.shown = menu.clone();
                Step::Show(menu)
            }
            Ok(Update::Marked(recorded)) => {
                self.flashed = Some(Instant::now());
                Step::Face(if recorded { Face::Tick } else { Face::Cross })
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
        if self.send(args) {
            // The system flips a check mark on the click, whether or not the command then works.
            self.shown.clear();
        }
    }
}
