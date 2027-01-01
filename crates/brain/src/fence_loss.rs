//! The person's yes to the `fence_loss` notice, which lets brain record people again. Only a
//! person gives it: by a click in a window the daemon opens, and where no window would be seen, at
//! a terminal. A request, which a model or a pipe can leave, only asks the daemon to open that
//! window; it is never the answer.

use std::path::{Path, PathBuf};

use anyhow::{Context, bail, ensure};
use brain_index::people::{acknowledge_loss_shown, loss_waiting};
use brain_index::store::{self, Store};
use brain_platform::dialog::{self, Answer, Ask, Screen};
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Privacy, is_folder, remove_any, write_atomic};
use jiff::{SignedDuration, Timestamp};

use crate::daemon;
use crate::import::wait_at_gate;
use crate::open_window::OpenWindow;
use crate::share::REQUESTS;

/// The request the daemon looks for. What it holds is never read.
pub const REQUEST: &str = store::FENCE_LOSS;
/// The store's key for what came of the last request that brought no yes: a code, a space and the
/// loss it was about. In the store and not in the folder anyone may leave a request in.
const SAID: &str = "fence_loss.said";
/// The store's key that is not empty while a window is open, so a daemon that starts and finds it
/// knows that window's answer went nowhere. It holds `OPENED` and the loss it is about.
const OPEN: &str = "fence_loss.open";
const OPENED: &str = "open ";
/// What whoever asked is told once the window is asked for. The daemon opens it after this is
/// said, or drops the request within `QUIET`, which only it knows. So this claims neither that the
/// window is up nor that it will be: one that did not open is said by the next reply.
pub const ASKED: &str = "brain has been told to ask the person in a window on their screen; \
    nobody is recorded until they say yes in it. If brain asked less than 10 minutes ago and was \
    not told yes, the window is not opened again for now. If the window cannot open, brain says \
    so the next time this is asked. Say so in plain words.";
/// Said before `ASKED` where brain cannot tell what there is to show a window on.
const UNSURE: &str = "brain could not tell whether this computer has a screen, so a yes typed \
    here does not count. If no window appears, they type `brain confirm fence_loss` in a Terminal \
    window they opened themselves, outside any sandbox. If brain still cannot tell, they open this \
    computer's screen by screen sharing and click the window there.";
/// No notice waits.
pub const NONE_WAITING: &str = "no fence_loss notice is waiting for a yes";
/// This computer cannot open brain's window: the terminal is the one way left.
pub const NO_WINDOW: &str = "brain cannot open a window on this computer, so it cannot take the \
    person's yes from here, and nobody is recorded. They can say yes by typing `brain confirm \
    fence_loss` in a terminal on this computer. Say so in plain words.";
/// As `NO_WINDOW`, for a terminal that is not the person's: typing the command there again would
/// come to the same.
pub const NOT_THEIR_TERMINAL: &str = "brain cannot open a window on this computer, and it does \
    not take this terminal as the person's: the command carries a caller id (`--caller` or \
    `BRAIN_CALLER`) or runs inside a Claude Code session (`CLAUDE_CODE_SESSION_ID`). Nobody is \
    recorded. They can say yes by typing `brain confirm fence_loss` in a terminal they opened \
    themselves, with neither. Say so in plain words.";
/// No daemon runs to open the window.
pub const NO_DAEMON: &str = "brain's background updating is not running, so it cannot ask the \
    person on their screen, and nobody is recorded. Say so in plain words.";

/// How long after a window that gave no yes no other one opens about the same loss, so a request
/// left over and over cannot keep asking. Kept in the daemon's memory.
const QUIET: SignedDuration = SignedDuration::from_mins(10);

/// What came of a request that brought no yes.
#[derive(Clone, Copy)]
enum Said {
    No,
    NotOpened,
    AskedAlready,
    Lost,
    Replaced,
}

impl Said {
    const ALL: [Said; 5] = [
        Said::No,
        Said::NotOpened,
        Said::AskedAlready,
        Said::Lost,
        Said::Replaced,
    ];

    /// What `SAID` holds for it. The words are never kept, so no other words are said.
    fn code(self) -> &'static str {
        match self {
            Said::No => "no",
            Said::NotOpened => "not-opened",
            Said::AskedAlready => "asked-already",
            Said::Lost => "lost",
            Said::Replaced => "replaced",
        }
    }

    fn text(self) -> &'static str {
        match self {
            Said::No => "the person did not say yes in the window, so recording stays paused",
            Said::NotOpened => {
                "the window did not open, so recording stays paused; brain can ask again in 10 \
                 minutes"
            }
            Said::AskedAlready => {
                "brain was asked again within 10 minutes of a window that brought no yes, so it \
                 opened no other; recording stays paused"
            }
            Said::Lost => {
                "brain restarted while its window was open, so an answer given there does not \
                 count; recording stays paused until brain asks again and they say yes"
            }
            Said::Replaced => {
                "brain's record changed while its window was open, so the yes given there did not \
                 count; recording stays paused until brain asks again and they say yes"
            }
        }
    }
}

const TITLE: &str = "Record people again?";
const TEXT: &str = "brain lost part of its record of who said no to being recorded. Until you \
    say yes, it records nobody.\n\nLet brain record people again, apart from those it still \
    knows said no? Past sessions stay paused.";
const YES: &str = "Record again";

/// Asks the daemon to open the window, once a notice waits and the window can open, with what
/// came of the last window if that is not yet said. Refused with `no_window` where none can open and
/// with `no_daemon` when no daemon runs; nothing is left behind then.
pub fn ask(
    dirs: &Dirs,
    no_window: &'static str,
    no_daemon: impl FnOnce() -> String,
) -> anyhow::Result<String> {
    ensure!(
        loss_waiting(&Store::open(&dirs.data)?)?.is_some(),
        NONE_WAITING
    );
    ensure!(dialog::can_show(), no_window);
    if !daemon::running(dirs) {
        bail!(no_daemon());
    }
    // Read before the request is left, so what comes of this one is never told as the last. Not
    // used up here: whoever asks is not the person.
    let last = said(dirs);
    let rel = Path::new(REQUESTS).join(REQUEST);
    write_atomic(&dirs.data, &rel, b"", Privacy::Private)?;
    wait_at_gate("BRAIN_TEST_FENCE_ASKED_GATE");
    let asked = match dialog::screen() {
        Screen::Unknown => format!("{UNSURE} {ASKED}"),
        _ => ASKED.to_string(),
    };
    Ok(match last {
        Some(last) => format!("Last time: {}.\n{asked}", last.text),
        None => asked,
    })
}

/// What came of the last request that brought no yes, while the loss it was about still waits.
pub fn said(dirs: &Dirs) -> Option<Kept> {
    let store = Store::open(&dirs.data).ok()?;
    let waits = loss_waiting(&store).ok()??;
    let (said, value) = kept(&store, &waits).ok()??;
    Some(Kept {
        text: said.text(),
        value,
    })
}

/// A result, to be marked once the person has been shown it.
pub struct Kept {
    pub text: &'static str,
    value: String,
}

impl Kept {
    /// Says it no more. Only this one: the daemon may have kept another since.
    pub fn seen(&self, dirs: &Dirs) -> anyhow::Result<()> {
        wait_at_gate("BRAIN_TEST_FENCE_SAID_GATE");
        Store::open(&dirs.data)?.clear_meta(SAID, &self.value)?;
        Ok(())
    }
}

/// The result kept about the loss `about` and not yet seen, with the value that holds it.
fn kept(store: &Store, about: &str) -> anyhow::Result<Option<(Said, String)>> {
    let value = store.meta(SAID)?.unwrap_or_default();
    let said = value
        .split_once(' ')
        .filter(|(_, of)| *of == about)
        .and_then(|(code, _)| Said::ALL.into_iter().find(|s| s.code() == code));
    Ok(said.map(|said| (said, value)))
}

/// Keeps what came of a request about the loss `about`, with no window open any more.
fn keep(store: &Store, about: &str, said: Said) -> anyhow::Result<()> {
    let kept = format!("{} {about}", said.code());
    store.set_metas(&[(SAID, &kept), (OPEN, "")])
}

/// Where a request is left, while the folder for them is brain's own: nothing is looked for or
/// removed through a link in its place.
fn request(dirs: &Dirs) -> Option<PathBuf> {
    let folder = dirs.data.join(REQUESTS);
    is_folder(&folder).then(|| folder.join(REQUEST))
}

/// Whether a request is left for the daemon.
fn waiting(dirs: &Dirs) -> bool {
    request(dirs).is_some_and(|path| std::fs::symlink_metadata(path).is_ok())
}

/// Whatever is there, a folder too: one that stayed would fail every look and every request.
fn drop_request(dirs: &Dirs) -> anyhow::Result<()> {
    if let Some(path) = request(dirs) {
        remove_any(&path)?;
    }
    Ok(())
}

/// What a window came to.
enum Outcome {
    Yes,
    Not(Said),
}

/// A window's outcome until the store has it, with the loss the window was shown for.
struct Owed {
    about: String,
    outcome: Outcome,
    line: String,
}

impl Owed {
    /// Puts it in the store, and gives the line to log.
    fn settle(&self, dirs: &Dirs) -> anyhow::Result<String> {
        let store = Store::open(&dirs.data)?;
        match self.outcome {
            Outcome::Yes => {
                if !acknowledge_loss_shown(&store, &self.about, OPEN)? {
                    match loss_waiting(&store)? {
                        Some(newer) => keep(&store, &newer, Said::Replaced)?,
                        None => store.set_meta(OPEN, "")?,
                    }
                    return Ok("fence_loss: the loss the window was about no longer waits".into());
                }
            }
            Outcome::Not(said) => keep(&store, &self.about, said)?,
        }
        Ok(self.line.clone())
    }
}

/// The daemon's side: the one window open about the notice, if any, with the loss it is about,
/// what an answered one came to until that is kept, and until when none opens.
#[derive(Default)]
pub struct Turn {
    asking: Option<(String, OpenWindow)>,
    owed: Option<Owed>,
    /// The loss whose window gave no yes, and when that window closed.
    quiet: Option<(String, Timestamp)>,
}

impl Turn {
    pub fn is_asking(&mut self) -> bool {
        self.asking.as_mut().is_some_and(|(_, w)| w.is_open())
    }

    /// Keeps it to be said that a window open when an earlier daemon ended has nobody to take its
    /// answer. Nothing where this turn still holds its window or what came of it.
    pub fn say_lost(&self, dirs: &Dirs) -> anyhow::Result<()> {
        if self.asking.is_some() || self.owed.is_some() {
            return Ok(());
        }
        let store = Store::open(&dirs.data)?;
        match store
            .meta(OPEN)?
            .as_deref()
            .and_then(|o| o.strip_prefix(OPENED))
        {
            Some(about) => keep(&store, about, Said::Lost),
            None => Ok(()),
        }
    }

    /// One look at `now`, which never waits: the open window's answer, or else the window for a
    /// waiting request. A request left while a window is open about the same loss is dropped, so
    /// it opens no second one, and so is one left within `QUIET` of a window that gave no yes
    /// about that loss. Opens nothing while
    /// `another_window` is open. Says what came of a window.
    pub fn turn(
        &mut self,
        dirs: &Dirs,
        now: Timestamp,
        another_window: bool,
    ) -> anyhow::Result<Option<String>> {
        if let Some((about, mut window)) = self.asking.take() {
            let Some(got) = window.take_answer() else {
                // A request about a loss that came since waits for this window to close.
                let shown = about.clone();
                // Back before anything that can fail: the window is still open.
                self.asking = Some((about, window));
                let other = waiting(dirs)
                    && loss_waiting(&Store::open(&dirs.data)?)?.is_some_and(|loss| loss != shown);
                if !other && waiting(dirs) {
                    drop_request(dirs)?;
                }
                return Ok(None);
            };
            let got = got.context("the window's thread stopped");
            let (outcome, line) = match got.and_then(|got| Ok(got?)) {
                // Only the click: what the request held, or that it was left, counts for nothing.
                Ok(Answer::Yes) => (
                    Outcome::Yes,
                    "fence_loss: the person said yes in the window; people may be recorded again"
                        .into(),
                ),
                Ok(Answer::No) => (
                    Outcome::Not(Said::No),
                    format!("fence_loss: {}", Said::No.text()),
                ),
                Err(e) => (
                    Outcome::Not(Said::NotOpened),
                    format!("fence_loss: the window did not open: {e:#}"),
                ),
            };
            if matches!(outcome, Outcome::Not(_)) {
                self.quiet = Some((about.clone(), now));
            }
            self.owed = Some(Owed {
                about,
                outcome,
                line,
            });
        }
        // Tried at each look until the store takes it, so an answer is not lost to a busy store.
        if let Some(owed) = &self.owed {
            let line = owed
                .settle(dirs)
                .context("fence_loss: what the window came to could not be kept yet")?;
            self.owed = None;
            return Ok(Some(line));
        }
        if another_window || !waiting(dirs) {
            return Ok(None);
        }
        if !dialog::can_show() {
            // Whoever asked was told brain says so if no window opens.
            let store = Store::open(&dirs.data)?;
            if let Some(about) = loss_waiting(&store)? {
                keep(&store, &about, Said::NotOpened)?;
            }
            drop_request(dirs)?;
            return Ok(None);
        }
        // The request goes only once the store has what comes of it, so a look the store is too
        // busy for is made again.
        let busy = "fence_loss: the request could not be put on record yet";
        let store = Store::open(&dirs.data).context(busy)?;
        let Some(about) = loss_waiting(&store).context(busy)? else {
            drop_request(dirs)?;
            return Ok(None);
        };
        if self
            .quiet
            .as_ref()
            .is_some_and(|(loss, closed)| *loss == about && *closed <= now && now < *closed + QUIET)
        {
            // What the person has not seen yet says more than that it was asked again.
            if kept(&store, &about).context(busy)?.is_none() {
                keep(&store, &about, Said::AskedAlready).context(busy)?;
            }
            drop_request(dirs)?;
            return Ok(None);
        }
        // On record first, so a stop while it is open is told from one that never opened.
        store
            .set_meta(OPEN, &format!("{OPENED}{about}"))
            .context(busy)?;
        if let Err(e) = drop_request(dirs) {
            // No window opens at this look, so none is on record as open.
            store.set_meta(OPEN, "")?;
            return Err(e);
        }
        let window = OpenWindow::open(|| {
            dialog::ask(&Ask::Confirm {
                title: TITLE,
                text: TEXT,
                yes: YES,
            })
        });
        self.asking = Some((about, window));
        Ok(None)
    }
}
