//! What waits for a person because a name brain checked for before is gone. The command, the room
//! guard, `status` and the daemon all compare through `brain_names::compare`. Nothing said here
//! holds a name, names the memory file or says how to forget: its reader may be the very session
//! the guard stops.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use anyhow::Context;
use brain::out;
use brain_names::{
    SEEN_FILE, SOURCES_FILE, Source, Waiting, Wanted, accept, compare, hold, holds_all, load,
    release, remember,
};
use brain_platform::dialog::{self, Answer, Ask};
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Privacy, remove, write_atomic};

use crate::daemon;
use crate::records::records;
use crate::share::REQUESTS;

/// The file of the requests folder that asks the daemon to look.
pub const REQUEST: &str = "names";
const GONE: &str = "a name listed before is gone, so nothing is checked until the person answers";
const UNREAD: &str = "what brain remembers of the names cannot be read, so nothing is checked";
const UNKEPT: &str = "a listed name cannot be remembered, so one that goes may not be noticed";

fn request(data: &Path) -> PathBuf {
    data.join(REQUESTS).join(REQUEST)
}

pub fn leave_request(data: &Path) -> io::Result<()> {
    let rel = Path::new(REQUESTS).join(REQUEST);
    write_atomic(data, &rel, b"", Privacy::Private)
}

/// Whether a request waits for the daemon.
fn requested(data: &Path) -> bool {
    std::fs::symlink_metadata(request(data)).is_ok()
}

/// Whether anything was ever remembered, so that a `names.toml` there is none of has gone.
pub fn remembered(data: &Path) -> bool {
    !std::fs::symlink_metadata(data.join(SEEN_FILE))
        .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
}

/// Remembers what `sources` hold and refuses while anything waits. Every source must be usable.
pub fn gate(data: &Path, sources: &[Source]) -> Result<(), &'static str> {
    remember(data, sources);
    let why = match compare(data, sources) {
        Ok(Waiting::Nothing) => return Ok(()),
        Ok(Waiting::Gone(_)) => GONE,
        Ok(Waiting::Damaged(_)) => UNREAD,
        Err(_) => return Err(UNREAD),
    };
    // A check that cannot leave one still refuses.
    let _ = leave_request(data);
    Err(why)
}

/// The sources of `names.toml`, all usable, or a line for each thing that stops them.
pub fn usable(config: &Path, data: &Path) -> Result<Vec<Source>, Vec<String>> {
    let sources = load(&Wanted {
        config: Some(config),
        lists: &[],
        rev: None,
        records: &|| records(data),
    })
    .map_err(|e| vec![e.to_string()])?;
    let unusable: Vec<String> = sources
        .iter()
        .filter_map(|s| Some(format!("{} {}", s.shown, s.names.as_ref().err()?)))
        .collect();
    if unusable.is_empty() {
        Ok(sources)
    } else {
        Err(unusable)
    }
}

/// What a person reads of the memory, once it has remembered what `sources` hold: what waits,
/// which stops every check, or else that a name cannot be remembered, which stops none. The flag
/// says which.
pub fn memory_line(data: &Path, sources: &[Source]) -> Option<(String, bool)> {
    // A check that could not write leaves it to a later one, and there may be none that can.
    remember(data, sources);
    let gone = match compare(data, sources) {
        Ok(Waiting::Nothing) => {
            let kept = matches!(holds_all(data, sources), Ok(true));
            return (!kept).then(|| (UNKEPT.into(), false));
        }
        Ok(Waiting::Gone(gone)) => gone,
        Ok(Waiting::Damaged(_)) | Err(_) => return Some((UNREAD.into(), true)),
    };
    let (names, are, wait) = if gone.count == 1 {
        ("name", "is", "waits")
    } else {
        ("names", "are", "wait")
    };
    let line = format!(
        "{} {names} listed before {are} gone and {wait} for your answer ({})",
        gone.count,
        numbered(&gone.sources)
    );
    Some((line, true))
}

/// `source 1`, or `sources 1, 2`.
fn numbered(sources: &BTreeSet<usize>) -> String {
    let numbers: Vec<String> = sources.iter().map(usize::to_string).collect();
    let plural = if numbers.len() == 1 { "" } else { "s" };
    format!("source{plural} {}", numbers.join(", "))
}

/// The lines of `brain names status`, and whether there is nothing to say.
pub fn state(config: &Path, data: &Path) -> (Vec<String>, bool) {
    let lines = match usable(config, data) {
        Ok(sources) => memory_line(data, &sources)
            .map(|(line, _)| line)
            .into_iter()
            .collect(),
        Err(unusable) => unusable,
    };
    let ready = lines.is_empty();
    (lines, ready)
}

/// What `brain status` adds where no room guard says it: nothing on a machine with no sources.
pub fn status_lines(config: &Path, data: &Path) -> Vec<String> {
    let there = std::fs::symlink_metadata(config.join(SOURCES_FILE)).is_ok();
    if !there && !remembered(data) {
        return Vec::new();
    }
    state(config, data)
        .0
        .iter()
        .map(|line| format!("names: {}", line.replace(char::is_control, " ")))
        .collect()
}

/// `brain names accept`: whether a window is asked for, or why none can be.
pub fn ask_again(dirs: &Dirs) -> Result<bool, String> {
    let sources = usable(&dirs.config, &dirs.data).map_err(|lines| lines.join("; "))?;
    match compare(&dirs.data, &sources) {
        Ok(Waiting::Nothing) => return Ok(false),
        Ok(_) => {}
        Err(_) => return Err(UNREAD.into()),
    }
    if !dialog::can_ask() {
        return Err("no window can open on this computer; brain's docs say what to do".into());
    }
    if !daemon::running(dirs) {
        return Err("brain is not running to open the window: start it with `brain start`".into());
    }
    release(&dirs.data)
        .and_then(|()| leave_request(&dirs.data))
        .map_err(|_| "the question cannot be left for brain".to_string())?;
    Ok(true)
}

/// The window open about what waits.
struct Asking {
    waiting: Waiting,
    answer: Receiver<io::Result<Answer>>,
}

/// The daemon's side of the question.
#[derive(Default)]
pub struct Turn {
    asking: Option<Asking>,
    /// A yes not carried out, or a window that did not work, left the set held: it is released at
    /// this turn or, while that cannot be written, a later one.
    owed: bool,
}

impl Turn {
    pub fn is_asking(&self) -> bool {
        self.asking.is_some()
    }

    /// One look: the open window's answer, or else the request left for one. It does not wait for
    /// that answer, though it loads every source. No window opens while `another_window` is open.
    pub fn turn(&mut self, dirs: &Dirs, another_window: bool) {
        if let Err(e) = self.step(dirs, another_window, dialog::can_ask()) {
            eprintln!("{}", out::terminal(&format!("names: {e:#}")));
        }
    }

    fn step(&mut self, dirs: &Dirs, another_window: bool, can_ask: bool) -> anyhow::Result<()> {
        let mut did = Ok(());
        if let Some(asking) = self.asking.take() {
            match asking.answer.try_recv() {
                Err(TryRecvError::Empty) => self.asking = Some(asking),
                got => {
                    did = got
                        .context("the window's thread stopped")
                        .and_then(|answer| answered(dirs, &asking.waiting, answer?));
                    self.owed = did.is_err();
                }
            }
        }
        if self.owed {
            self.owed = release(&dirs.data).is_err();
        }
        if self.asking.is_none() && !another_window {
            self.asking = look(dirs, can_ask)?;
        }
        did
    }
}

/// Acts on a window's answer. A no leaves the set held. An error is a yes that was not carried
/// out, after which nothing may stay held.
fn answered(dirs: &Dirs, waiting: &Waiting, answer: Answer) -> anyhow::Result<()> {
    if answer == Answer::No {
        return Ok(());
    }
    // As the sources are now: a name put back since is not forgotten.
    let sources =
        usable(&dirs.config, &dirs.data).map_err(|why| anyhow::anyhow!(why.join("; ")))?;
    Ok(accept(&dirs.data, waiting, &sources)?)
}

/// The window for a request, once what it asks about is held: a daemon that stops with it open
/// leaves it unanswered. None with nothing new to ask, or while a source cannot be used.
fn look(dirs: &Dirs, can_ask: bool) -> anyhow::Result<Option<Asking>> {
    if !requested(&dirs.data) {
        return Ok(None);
    }
    remove(&request(&dirs.data))?;
    // Where no window opens, to hold and release would only write, at every check.
    if !can_ask {
        return Ok(None);
    }
    let Ok(sources) = usable(&dirs.config, &dirs.data) else {
        return Ok(None);
    };
    let waiting = compare(&dirs.data, &sources)?;
    if !hold(&dirs.data, &waiting)? {
        return Ok(None);
    }
    let (title, text, yes) = window(&waiting);
    let (tx, answer) = mpsc::channel();
    std::thread::spawn(move || {
        let text = &text;
        let _ = tx.send(dialog::ask(&Ask::Confirm { title, text, yes }));
    });
    Ok(Some(Asking { waiting, answer }))
}

/// The title, text and button of the window.
fn window(waiting: &Waiting) -> (&'static str, String, &'static str) {
    let Waiting::Gone(gone) = waiting else {
        return (
            "Start the memory of names again?",
            "What brain remembers of the names it checks for cannot be read. Start again from the \
             lists as they are now?"
                .into(),
            "Start again",
        );
    };
    let (names, are, them) = if gone.count == 1 {
        ("name", "is", "it")
    } else {
        ("names", "are", "them")
    };
    let text = format!(
        "{} {names} that brain checked for before {are} gone from {} of {SOURCES_FILE}. brain \
         cannot say which. Forget {them}? Until you answer yes, nothing is checked.",
        gone.count,
        numbered(&gone.sources)
    );
    let yes = if gone.count == 1 {
        "Forget it"
    } else {
        "Forget them"
    };
    ("Forget removed names?", text, yes)
}

#[cfg(test)]
mod tests {
    use brain_platform::fs::create_dir_private;

    use super::*;

    fn put(dir: &Path, name: &str, text: &str) {
        write_atomic(dir, Path::new(name), text.as_bytes(), Privacy::Private).unwrap();
    }

    /// A home with a name gone since it was remembered, and what then waits. The name is made up.
    fn one_gone() -> (tempfile::TempDir, Dirs, Waiting) {
        let home = tempfile::tempdir().unwrap();
        let dirs = Dirs::from_home(home.path());
        let list = home.path().join("list");
        let sources = format!("[[source]]\nfiles = '{}'\n", list.display());
        create_dir_private(&dirs.config).unwrap();
        put(&dirs.config, SOURCES_FILE, &sources);
        put(home.path(), "list", "Zorblat Widgets\nQuill Vantor\n");
        remember(&dirs.data, &usable(&dirs.config, &dirs.data).unwrap());
        put(home.path(), "list", "Quill Vantor\n");
        let waiting = compare(&dirs.data, &usable(&dirs.config, &dirs.data).unwrap()).unwrap();
        (home, dirs, waiting)
    }

    /// Only a panic ends the window's thread with no answer, which no window can be made to do.
    #[test]
    fn a_lost_window_thread_holds_nothing() {
        let (_home, dirs, waiting) = one_gone();
        assert!(hold(&dirs.data, &waiting).unwrap());
        let (lost, answer) = mpsc::channel();
        drop(lost);
        let mut daemon = Turn {
            asking: Some(Asking { waiting, answer }),
            owed: false,
        };
        daemon.turn(&dirs, false);
        let again = compare(&dirs.data, &usable(&dirs.config, &dirs.data).unwrap()).unwrap();
        assert!(hold(&dirs.data, &again).unwrap(), "asked again");
    }

    /// Only Linux and Windows open no window, and a test there runs the daemon itself.
    #[test]
    fn where_no_window_opens_the_request_is_taken_and_nothing_is_held() {
        let (_home, dirs, waiting) = one_gone();
        leave_request(&dirs.data).unwrap();
        Turn::default().step(&dirs, false, false).unwrap();
        assert!(!requested(&dirs.data));
        assert!(hold(&dirs.data, &waiting).unwrap(), "nothing was held");
    }
}
