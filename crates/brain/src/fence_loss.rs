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
use brain_platform::fs::{Privacy, read_regular, remove_any, write_atomic};
use jiff::{SignedDuration, Timestamp};

use crate::daemon;
use crate::share::REQUESTS;

/// The request the daemon looks for. What it holds is never read.
pub const REQUEST: &str = "fence_loss";
/// What came of the last window that gave no yes, said once by the next reply or `brain status`.
const SAID: &str = "fence_loss.said";
/// There while a window is open, so a daemon that starts and finds it knows that window's answer
/// went nowhere.
const OPEN: &str = "fence_loss.open";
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

/// The most of `SAID` that is read: more than any code, so a longer file is none.
const SAID_BYTES: u64 = 64;
/// How long after a window that gave no yes no other one opens, so a request left over and over
/// cannot keep asking. Kept in the daemon's memory; the terminal is never held by it.
const QUIET: SignedDuration = SignedDuration::from_mins(10);

/// What came of a request that brought no yes.
#[derive(Clone, Copy)]
enum Said {
    No,
    NotOpened,
    AskedAlready,
    NotKept,
    Lost,
}

impl Said {
    const ALL: [Said; 5] = [
        Said::No,
        Said::NotOpened,
        Said::AskedAlready,
        Said::NotKept,
        Said::Lost,
    ];

    /// What `SAID` holds for it. The words are never in the file, so no other words are said.
    fn code(self) -> &'static str {
        match self {
            Said::No => "no",
            Said::NotOpened => "not-opened",
            Said::AskedAlready => "asked-already",
            Said::NotKept => "not-kept",
            Said::Lost => "lost",
        }
    }

    fn text(self) -> &'static str {
        match self {
            Said::No => "the person did not say yes in the window, so recording stays paused",
            Said::NotOpened => {
                "the window did not open, so recording stays paused; the person can also say yes \
                 by typing `brain confirm fence_loss` in a terminal on this computer"
            }
            Said::AskedAlready => {
                "brain asked in a window less than 10 minutes ago and was not told yes, so it has \
                 not asked again yet; recording stays paused"
            }
            Said::NotKept => {
                "the person said yes in the window, but brain could not keep it, so recording \
                 stays paused until brain asks again and they say yes"
            }
            Said::Lost => {
                "brain restarted while its window was open, so an answer given there does not \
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
    ensure!(loss_waiting(&Store::open(&dirs.data)?)?, NONE_WAITING);
    ensure!(dialog::can_ask(), no_window);
    if !daemon::running(dirs) {
        bail!(no_daemon());
    }
    leave(dirs, REQUEST, b"")?;
    Ok(match take_said(dirs) {
        Some(said) => format!("Last time: {said}.\n{ASKED}"),
        None => ASKED.to_string(),
    })
}

/// Takes the person's yes, and drops what an earlier window came to: it no longer holds. `false`
/// when no notice waited for it.
pub fn take_yes(data: &Path) -> anyhow::Result<bool> {
    let waited = acknowledge_loss(&Store::open(data)?)?;
    // One that stays is not said: `take_said` asks whether the notice still waits.
    let _ = remove_any(&data.join(REQUESTS).join(SAID));
    Ok(waited)
}

/// What came of the last window that gave no yes, once: it is gone when read, and not said when
/// the person has said yes since. One that cannot be read is left for the next time, and so is one
/// the daemon writes after this found none.
pub fn take_said(dirs: &Dirs) -> Option<&'static str> {
    let path = dirs.data.join(REQUESTS).join(SAID);
    // Only a code the daemon leaves is said, in brain's own words. A link, a pipe or anything else there is dropped unread,
    // and the read never waits.
    let Some(read) = read_regular(&path, SAID_BYTES).ok()? else {
        if std::fs::symlink_metadata(&path).is_ok_and(|m| !m.is_file()) {
            let _ = remove_any(&path);
        }
        return None;
    };
    let waits = loss_waiting(&Store::open(&dirs.data).ok()?).ok()?;
    remove_any(&path).ok()?;
    let said = Said::ALL
        .into_iter()
        .find(|s| s.code().as_bytes() == read)?;
    waits.then(|| said.text())
}

fn leave(dirs: &Dirs, name: &str, bytes: &[u8]) -> anyhow::Result<()> {
    let rel = Path::new(REQUESTS).join(name);
    Ok(write_atomic(&dirs.data, &rel, bytes, Privacy::Private)?)
}

fn leave_said(dirs: &Dirs, said: Said) -> anyhow::Result<()> {
    leave(dirs, SAID, said.code().as_bytes())
}

/// Leaves it to be said that a window open when an earlier daemon ended has nobody to take its
/// answer. For a daemon that starts, before its first `Turn`.
pub fn say_lost(dirs: &Dirs) -> anyhow::Result<()> {
    let open = dirs.data.join(REQUESTS).join(OPEN);
    if std::fs::symlink_metadata(&open).is_ok() {
        leave_said(dirs, Said::Lost)?;
        remove_any(&open)?;
    }
    Ok(())
}

/// Whether a request is left for the daemon.
fn waiting(dirs: &Dirs) -> bool {
    std::fs::symlink_metadata(dirs.data.join(REQUESTS).join(REQUEST)).is_ok()
}

/// Whatever is there, a folder too: one that stayed would fail every look and every request.
fn drop_request(dirs: &Dirs) -> anyhow::Result<()> {
    Ok(remove_any(&dirs.data.join(REQUESTS).join(REQUEST))?)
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
                Ok(Answer::Yes) => match take_yes(&dirs.data) {
                    Ok(waited) => (
                        None,
                        waited.then(|| {
                            "fence_loss: the person said yes in the window; people may be \
                             recorded again"
                                .into()
                        }),
                    ),
                    Err(e) => (
                        Some(Said::NotKept),
                        Some(format!("fence_loss: the yes could not be kept: {e:#}")),
                    ),
                },
                Ok(Answer::No) => (
                    Some(Said::No),
                    Some(format!("fence_loss: {}", Said::No.text())),
                ),
                Err(e) => (
                    Some(Said::NotOpened),
                    Some(format!("fence_loss: the window did not open: {e:#}")),
                ),
            };
            // A yes that was not kept is asked for again as soon as anyone asks.
            if matches!(said, Some(Said::No | Said::NotOpened)) {
                self.quiet_until = Some(now + QUIET);
            }
            if let Some(said) = said {
                leave_said(dirs, said)?;
            }
            remove_any(&dirs.data.join(REQUESTS).join(OPEN))?;
            return Ok(line);
        }
        if another_window || !waiting(dirs) {
            return Ok(None);
        }
        drop_request(dirs)?;
        if !dialog::can_ask() || !loss_waiting(&Store::open(&dirs.data)?)? {
            return Ok(None);
        }
        if self.quiet_until.is_some_and(|until| now < until) {
            leave_said(dirs, Said::AskedAlready)?;
            return Ok(None);
        }
        // On record first, so a stop while it is open is told from one that never opened.
        leave(dirs, OPEN, b"")?;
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
