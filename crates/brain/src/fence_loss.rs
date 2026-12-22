//! The person's yes to the `fence_loss` notice, which lets brain record people again. Only a
//! person gives it: at a terminal, or by a click in a window the daemon opens. A request, which a
//! model or a pipe can leave, only asks the daemon to open that window; it is never the answer.

use std::io;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use anyhow::{Context, bail, ensure};
use brain_index::people::{acknowledge_loss, loss_waiting};
use brain_index::store::Store;
use brain_platform::dialog::{self, Answer, Ask};
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Privacy, read_regular, remove, remove_any, write_atomic};
use jiff::{SignedDuration, Timestamp};

use crate::daemon;
use crate::out::terminal;
use crate::share::REQUESTS;

/// The request the daemon looks for. What it holds is never read.
pub const REQUEST: &str = "fence_loss";
/// What came of the last window that gave no yes, said once by the next reply or `brain status`.
const SAID: &str = "fence_loss.said";
/// What whoever asked is told once the window is asked for. The daemon opens it after this is
/// said, or drops the request within `QUIET`, which only it knows. So this claims neither that the
/// window is up nor that it will be: one that did not open is said by the next reply.
pub const ASKED: &str = "brain has been told to ask the person in a window on their screen; \
    nobody is recorded until they say yes in it. If brain asked less than 10 minutes ago and was \
    not told yes, the window is not opened again for now. If the window cannot open, brain says \
    so the next time this is asked. Say so in plain words.";
/// No notice waits.
pub const NONE_WAITING: &str = "no fence_loss notice is waiting for a yes";
/// This computer cannot open brain's window: the terminal is the one way left.
pub const NO_WINDOW: &str = "brain cannot open a window on this computer, so it cannot take the \
    person's yes from here, and nobody is recorded. They can say yes by typing `brain confirm \
    fence_loss` in a terminal on this computer. Say so in plain words.";
/// No daemon runs to open the window.
pub const NO_DAEMON: &str = "brain's background updating is not running, so it cannot ask the \
    person on their screen, and nobody is recorded. Say so in plain words.";

/// The most of `SAID` that is read: what the daemon writes there is one short line.
const SAID_BYTES: u64 = 4096;
/// How long after a window that gave no yes no other one opens, so a request left over and over
/// cannot keep asking. Kept in the daemon's memory; the terminal is never held by it.
const QUIET: SignedDuration = SignedDuration::from_mins(10);
const NOT_OPENED: &str = "the window did not open, so recording stays paused";
const SAID_NO: &str = "the person did not say yes in the window, so recording stays paused";
const ASKED_ALREADY: &str = "brain asked in a window less than 10 minutes ago and was not told \
    yes, so it has not asked again yet; recording stays paused";

const TITLE: &str = "Record people again?";
const TEXT: &str = "brain lost part of its record of who said no to being recorded. Until you \
    say yes, it records nobody.\n\nLet brain record people again, apart from those it still \
    knows said no? Past sessions stay paused.";
const YES: &str = "Record again";

/// Asks the daemon to open the window, once a notice waits and the window can open, with what
/// came of the last window if that is not yet said. Refused with `no_daemon` when no daemon runs;
/// nothing is left behind then.
pub fn ask(dirs: &Dirs, no_daemon: impl FnOnce() -> String) -> anyhow::Result<String> {
    ensure!(loss_waiting(&Store::open(&dirs.data)?)?, NONE_WAITING);
    ensure!(dialog::can_ask(), NO_WINDOW);
    if !daemon::running(dirs) {
        bail!(no_daemon());
    }
    let rel = Path::new(REQUESTS).join(REQUEST);
    write_atomic(&dirs.data, &rel, b"", Privacy::Private)?;
    Ok(match take_said(dirs) {
        Some(said) => format!("Last time: {said}.\n{ASKED}"),
        None => ASKED.to_string(),
    })
}

/// What came of the last window that gave no yes, once: it is gone when read. One that cannot be
/// read is left for the next time, and so is one the daemon writes after this found none.
pub fn take_said(dirs: &Dirs) -> Option<String> {
    let path = dirs.data.join(REQUESTS).join(SAID);
    // Only the daemon's own file is said. A link, a pipe or anything else there is dropped unread,
    // and the read never waits.
    let Some(read) = read_regular(&path, SAID_BYTES).ok()? else {
        if std::fs::symlink_metadata(&path).is_ok_and(|m| !m.is_file()) {
            let _ = remove_any(&path);
        }
        return None;
    };
    remove_any(&path).ok()?;
    // Stripped once here, as `brain status` strips its lines, so every door says the same text.
    let said = terminal(String::from_utf8_lossy(&read).trim());
    Some(said.trim().to_string()).filter(|s| !s.is_empty())
}

fn leave_said(dirs: &Dirs, said: &str) -> anyhow::Result<()> {
    write_atomic(
        &dirs.data,
        &Path::new(REQUESTS).join(SAID),
        said.as_bytes(),
        Privacy::Private,
    )?;
    Ok(())
}

/// Whether a request is left for the daemon.
fn waiting(dirs: &Dirs) -> bool {
    std::fs::symlink_metadata(dirs.data.join(REQUESTS).join(REQUEST)).is_ok()
}

fn drop_request(dirs: &Dirs) -> anyhow::Result<()> {
    Ok(remove(&dirs.data.join(REQUESTS).join(REQUEST))?)
}

/// The daemon's side: the one window open about the notice, if any, and until when none opens.
#[derive(Default)]
pub struct Turn {
    asking: Option<Receiver<io::Result<Answer>>>,
    quiet_until: Option<Timestamp>,
}

impl Turn {
    pub fn is_asking(&self) -> bool {
        self.asking.is_some()
    }

    /// One look at `now`, which never waits: the open window's answer, or else the window for a
    /// waiting request. A request left while a window is open is dropped, so it opens no second
    /// one, and so is one left within `QUIET` of a window that gave no yes. Opens nothing while
    /// `another_window` is open. Says what came of a window.
    pub fn turn(
        &mut self,
        dirs: &Dirs,
        now: Timestamp,
        another_window: bool,
    ) -> anyhow::Result<Option<String>> {
        if let Some(answer) = self.asking.take() {
            let got = match answer.try_recv() {
                Err(TryRecvError::Empty) => {
                    self.asking = Some(answer);
                    if waiting(dirs) {
                        drop_request(dirs)?;
                    }
                    return Ok(None);
                }
                got => got.context("the window's thread stopped"),
            };
            let (said, line) = match got.and_then(|got| Ok(got?)) {
                // Only the click: what the request held, or that it was left, counts for nothing.
                Ok(Answer::Yes) => {
                    return Ok(acknowledge_loss(&Store::open(&dirs.data)?)?.then(|| {
                        "fence_loss: the person said yes in the window; people may be \
                         recorded again"
                            .into()
                    }));
                }
                Ok(Answer::No) => (SAID_NO, format!("fence_loss: {SAID_NO}")),
                Err(e) => (
                    NOT_OPENED,
                    format!("fence_loss: the window did not open: {e:#}"),
                ),
            };
            self.quiet_until = Some(now + QUIET);
            leave_said(dirs, said)?;
            return Ok(Some(line));
        }
        if another_window || !waiting(dirs) {
            return Ok(None);
        }
        drop_request(dirs)?;
        if !dialog::can_ask() || !loss_waiting(&Store::open(&dirs.data)?)? {
            return Ok(None);
        }
        if self.quiet_until.is_some_and(|until| now < until) {
            leave_said(dirs, ASKED_ALREADY)?;
            return Ok(None);
        }
        let (tx, answer) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(dialog::ask(&Ask::Confirm {
                title: TITLE,
                text: TEXT,
                yes: YES,
            }));
        });
        self.asking = Some(answer);
        Ok(None)
    }
}
