//! brain's tray: holds `tray.lock` while the icon shows, and does nothing but run `brain`
//! commands, so each action has one implementation. The daemon records only while the lock is
//! held.

mod installed;
mod menu;

use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use brain_platform::fs::Lock;
use brain_platform::gui::{App, Entry, Face, KEYS, Shortcut, Step};

use menu::{MARK, marks, words};

pub use installed::{Installed, LIMIT, pass_on, trailing};
pub use menu::{Clicked, Controller};

/// How often the menu is read again when nobody clicked.
const REFRESH: Duration = Duration::from_secs(10);
/// How long a tick or a cross stays on the icon.
pub const FLASH: Duration = Duration::from_secs(1);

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
    /// The menu, and the clicks that ran before it was read.
    Menu(Vec<Entry>, Vec<Arc<[String]>>),
    Marked(bool),
    Quit(Ended),
}

/// The running icon. Each command runs on its own thread, since one may wait for a person, and the
/// menu and the host are asked for on others, so none holds up the icon or another click.
pub struct Tray {
    run: Box<dyn Fn(Arc<[String]>) + Send>,
    /// The clicks whose own menu has not been taken, and whose line every menu taken since offers.
    running: Vec<Arc<[String]>>,
    /// The clicks that ran before the menus read since the last one taken.
    finished: Vec<Arc<[String]>>,
    updates: Receiver<Update>,
    /// Dropped with the tray, which ends the host's thread.
    _watching: Sender<()>,
    /// The last menu taken, with no word of the shortcut.
    read: Vec<Entry>,
    /// What the host was last given, or nothing once a click may have changed what it draws.
    shown: Vec<Entry>,
    /// The last menu read, until a tick has room to show it.
    unshown: Option<Vec<Entry>>,
    /// Whether the last menu read can mark, so the shortcut has something to do.
    can_mark: bool,
    /// How asking for the shortcut went, which the menu says.
    shortcut: Option<Shortcut>,
    /// The answer to a mark that the icon has yet to say: whether it was recorded.
    marked: Option<bool>,
    flash: Duration,
    /// When the icon began to say an answer, and which.
    flashed: Option<(Instant, bool)>,
    ended: Ended,
}

impl Tray {
    pub fn new<B: Brain + 'static>(
        controller: Controller<B>,
        host: impl Fn() -> bool + Send + 'static,
        host_every: Duration,
        flash: Duration,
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
        let (reader, say) = (controller.clone(), send.clone());
        std::thread::spawn(move || {
            let mut ran = Vec::new();
            loop {
                if send.send(Update::Menu(reader.menu(), ran)).is_err() {
                    return;
                }
                ran = match finished.recv_timeout(REFRESH) {
                    Err(RecvTimeoutError::Disconnected) => return,
                    first => first.into_iter().chain(finished.try_iter()).collect(),
                };
            }
        });
        let run = move |args: Arc<[String]>| {
            let (controller, done, say) = (controller.clone(), done.clone(), say.clone());
            std::thread::spawn(move || {
                match controller.click(&args) {
                    Clicked::Quit => {
                        let _ = say.send(Update::Quit(Ended::Quit));
                        return;
                    }
                    Clicked::Marked(recorded) => {
                        let _ = say.send(Update::Marked(recorded));
                    }
                    Clicked::Done => {}
                }
                let _ = done.send(args);
            });
        };
        Tray {
            run: Box::new(run),
            running: Vec::new(),
            finished: Vec::new(),
            updates,
            _watching: watching,
            read: shown.clone(),
            shown,
            unshown: None,
            can_mark: false,
            shortcut: None,
            flash,
            marked: None,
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

    /// Has `args` run, unless they already are and once is enough.
    fn send(&mut self, args: &[String]) {
        // A line offered ever since it was clicked is impatience when clicked again, not a second
        // wish. A delete again covers the time since the first, and each mark is of its own moment.
        let again = marks(args) || args.iter().any(|a| a == "forget");
        if again || !self.running.iter().any(|line| **line == *args) {
            let line: Arc<[String]> = args.into();
            self.running.push(line.clone());
            (self.run)(line);
        }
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
        self.shortcut = Some(shortcut);
        self.shown = self.noted(self.read.clone());
    }

    fn pressed(&mut self) {
        if self.can_mark {
            self.send(&words(MARK));
        }
    }

    fn tick(&mut self) -> Step {
        while let Ok(update) = self.updates.try_recv() {
            match update {
                Update::Menu(menu, ran) => {
                    self.finished.extend(ran);
                    self.unshown = Some(menu);
                }
                // One cross among them is what the icon says.
                Update::Marked(recorded) => {
                    self.marked = Some(recorded && self.marked != Some(false));
                }
                Update::Quit(ended) => {
                    self.ended = ended;
                    return Step::Quit;
                }
            }
        }
        let over = self
            .flashed
            .is_some_and(|(at, _)| at.elapsed() >= self.flash);
        // A cross stays its full time, so a tick waits until it is over.
        let waits = self.marked == Some(true) && matches!(self.flashed, Some((_, false))) && !over;
        if !waits && let Some(recorded) = self.marked.take() {
            self.flashed = Some((Instant::now(), recorded));
            return Step::Face(if recorded { Face::Tick } else { Face::Cross });
        }
        if over {
            self.flashed = None;
            return Step::Face(Face::Ring);
        }
        let Some(menu) = self.unshown.take() else {
            return Step::Stay;
        };
        // Only now: until this menu is taken a person has the old one, and a click there of a
        // line that has run is the same wish.
        let finished = std::mem::take(&mut self.finished);
        let done = |line: &Arc<_>| finished.iter().any(|click| Arc::ptr_eq(click, line));
        self.running
            .retain(|line| !done(line) && menu::offers(&menu, line));
        // Only now: a shortcut newly wanted turns this step into a menu, and would lose a Quit.
        let mark = |e: &Entry| matches!(e, Entry::Item { args, .. } if marks(args));
        self.can_mark = menu.iter().any(mark);
        if !self.can_mark {
            self.shortcut = None;
        }
        self.read = menu;
        let menu = self.noted(self.read.clone());
        if menu == self.shown {
            return Step::Stay;
        }
        self.shown = menu.clone();
        Step::Show(menu)
    }

    fn clicked(&mut self, args: &[String]) {
        // The system flips a check mark on the click, whether or not the command then works.
        self.shown.clear();
        self.send(args);
    }
}
