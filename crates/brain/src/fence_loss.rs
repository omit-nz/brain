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
use brain_platform::fs::{Privacy, remove, write_atomic};

use crate::daemon;
use crate::share::REQUESTS;

/// The request the daemon looks for. What it holds is never read.
pub const REQUEST: &str = "fence_loss";
/// What whoever asked is told once the window is asked for.
pub const ASKED: &str = "brain is asking the person in a window on their screen; nobody is \
    recorded until they say yes there. Say so in plain words.";
/// No notice waits.
pub const NONE_WAITING: &str = "no fence_loss notice is waiting for a yes";
/// This computer cannot open brain's window: the terminal is the one way left.
pub const NO_WINDOW: &str = "brain cannot open a window on this computer, so it cannot take the \
    person's yes from here, and nobody is recorded. They can say yes by typing `brain confirm \
    fence_loss` in a terminal on this computer. Say so in plain words.";
/// No daemon runs to open the window.
pub const NO_DAEMON: &str = "brain's background updating is not running, so it cannot ask the \
    person on their screen, and nobody is recorded. Say so in plain words.";

const TITLE: &str = "Record people again?";
const TEXT: &str = "brain lost part of its record of who said no to being recorded. Until you \
    say yes, it records nobody.\n\nLet brain record people again, apart from those it still \
    knows said no? Past sessions stay paused.";
const YES: &str = "Record again";

/// Asks the daemon to open the window, once a notice waits and the window can open. Refused
/// with `no_daemon` when no daemon runs; nothing is left behind then.
pub fn ask(dirs: &Dirs, no_daemon: impl FnOnce() -> String) -> anyhow::Result<&'static str> {
    ensure!(loss_waiting(&Store::open(&dirs.data)?)?, NONE_WAITING);
    ensure!(dialog::can_ask(), NO_WINDOW);
    if !daemon::running(dirs) {
        bail!(no_daemon());
    }
    let rel = Path::new(REQUESTS).join(REQUEST);
    write_atomic(&dirs.data, &rel, b"", Privacy::Private)?;
    Ok(ASKED)
}

/// Whether a request is left for the daemon.
fn waiting(dirs: &Dirs) -> bool {
    std::fs::symlink_metadata(dirs.data.join(REQUESTS).join(REQUEST)).is_ok()
}

/// The daemon's side: the one window open about the notice, if any.
#[derive(Default)]
pub struct Turn {
    asking: Option<Receiver<io::Result<Answer>>>,
}

impl Turn {
    pub fn is_asking(&self) -> bool {
        self.asking.is_some()
    }

    /// One look, which never waits: the open window's answer, or else the window for a waiting
    /// request. A request left while a window is open is dropped, so it opens no second one.
    /// Opens nothing while `another_window` is open. Says what came of a window.
    pub fn turn(&mut self, dirs: &Dirs, another_window: bool) -> anyhow::Result<Option<String>> {
        if let Some(answer) = self.asking.take() {
            let got = match answer.try_recv() {
                Err(TryRecvError::Empty) => {
                    self.asking = Some(answer);
                    if waiting(dirs) {
                        remove(&dirs.data.join(REQUESTS).join(REQUEST))?;
                    }
                    return Ok(None);
                }
                got => got.context("the window's thread stopped")?,
            };
            return match got.context("fence_loss: the window did not open")? {
                // Only the click: what the request held, or that it was left, counts for nothing.
                Answer::Yes if acknowledge_loss(&Store::open(&dirs.data)?)? => Ok(Some(
                    "fence_loss: the person said yes in the window; people may be recorded again"
                        .into(),
                )),
                Answer::Yes => Ok(None),
                Answer::No => Ok(Some(
                    "fence_loss: the window was not answered yes; nobody is recorded".into(),
                )),
            };
        }
        if another_window || !waiting(dirs) {
            return Ok(None);
        }
        remove(&dirs.data.join(REQUESTS).join(REQUEST))?;
        if !dialog::can_ask() || !loss_waiting(&Store::open(&dirs.data)?)? {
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
