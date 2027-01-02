//! What waits for a person because a name brain checked for before is gone. The command, the room
//! guard, `status` and the daemon all compare through `brain_names::compare`. Nothing said here
//! holds a name, names the memory file or says how to forget: its reader may be the very session
//! the guard stops.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use brain::out;
use brain_names::{
    SEEN_FILE, SOURCES_FILE, Source, Waiting, Wanted, accept, compare, held, hold, holds_all, load,
    release, remember, try_release,
};
use brain_platform::dialog::{self, Answer, Ask};
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Privacy, remove, write_atomic};

use crate::daemon::{self, Daemon};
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
    let waiting = compare(data, sources).map_err(|_| UNREAD)?;
    let why = match waiting {
        Waiting::Nothing => return Ok(()),
        Waiting::Gone(_) => GONE,
        Waiting::Damaged(_) => UNREAD,
    };
    // A set held already is not asked again, so no request is left for it. A check that cannot
    // leave one still refuses.
    if !matches!(held(data, &waiting), Ok(true)) {
        let _ = leave_request(data);
    }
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
    let Ok(waiting) = compare(data, sources) else {
        return Some((UNREAD.into(), true));
    };
    // Held after a no, or with its window open: this asks again.
    let again = if matches!(held(data, &waiting), Ok(true)) {
        "; `brain names accept` asks again"
    } else {
        ""
    };
    let gone = match waiting {
        Waiting::Nothing => {
            let kept = matches!(holds_all(data, sources), Ok(true));
            return (!kept).then(|| (UNKEPT.into(), false));
        }
        Waiting::Gone(gone) => gone,
        Waiting::Damaged(_) => return Some((format!("{UNREAD}{again}"), true)),
    };
    let (names, are, wait) = if gone.count == 1 {
        ("name", "is", "waits")
    } else {
        ("names", "are", "wait")
    };
    let line = format!(
        "{} {names} listed before {are} gone and {wait} for your answer ({}){again}",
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
    let there = !std::fs::symlink_metadata(config.join(SOURCES_FILE))
        .is_err_and(|e| e.kind() == io::ErrorKind::NotFound);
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
    match daemon::look(dirs) {
        Daemon::Serving => {}
        seen => {
            return Err(daemon::not_serving(
                seen,
                "brain is not running to open the window: start it with `brain start`",
            ));
        }
    }
    release(&dirs.data)
        .and_then(|()| leave_request(&dirs.data))
        .map_err(|_| "the question cannot be left for brain".to_string())?;
    Ok(true)
}

/// How the daemon reads the sources. A test gives its own.
type Load = Arc<dyn Fn(&Dirs) -> Result<Vec<Source>, Vec<String>> + Send + Sync>;

/// How a question ended: whether what it held is to be released, and what went wrong.
struct Done {
    release: bool,
    did: anyhow::Result<()>,
}

/// The daemon's side of the question.
pub struct Turn {
    /// The thread that loads the sources, asks, and acts on the answer.
    asking: Option<Receiver<Done>>,
    /// A yes not carried out, or a window that did not work, left the set held: it is released at
    /// this turn or, while that cannot be written, a later one.
    owed: bool,
    load: Load,
}

impl Default for Turn {
    fn default() -> Turn {
        Turn {
            asking: None,
            owed: false,
            load: Arc::new(|dirs: &Dirs| usable(&dirs.config, &dirs.data)),
        }
    }
}

impl Turn {
    pub fn is_asking(&self) -> bool {
        self.asking.is_some()
    }

    /// One look: how the last question ended, or else the request left for one. It waits for
    /// neither a source to load nor an answer. No window opens while `another_window` is open.
    pub fn turn(&mut self, dirs: &Dirs, another_window: bool) {
        if let Err(e) = self.step(dirs, another_window, dialog::can_ask()) {
            eprintln!("{}", out::terminal(&format!("names: {e:#}")));
        }
    }

    fn step(&mut self, dirs: &Dirs, another_window: bool, can_ask: bool) -> anyhow::Result<()> {
        let mut did = Ok(());
        if let Some(asking) = self.asking.take() {
            match asking.try_recv() {
                Err(TryRecvError::Empty) => self.asking = Some(asking),
                got => {
                    daemon::told("names done");
                    let done = got.unwrap_or_else(|_| Done {
                        release: true,
                        did: Err(anyhow::anyhow!("the window's thread stopped")),
                    });
                    self.owed = done.release;
                    did = done.did;
                }
            }
        }
        if self.owed {
            self.owed = try_release(&dirs.data).is_err();
        }
        // The first error is the one said, and a request waits while a set is still to release.
        did?;
        if self.asking.is_none() && !self.owed && !another_window && requested(&dirs.data) {
            remove(&request(&dirs.data))?;
            // Where no window opens, to hold and release would only write, at every check.
            if can_ask {
                self.asking = Some(self.start(dirs));
            }
        }
        Ok(())
    }

    /// Asks on a thread of its own: a load of the sources can take seconds.
    fn start(&self, dirs: &Dirs) -> Receiver<Done> {
        let (tx, done) = mpsc::channel();
        let (dirs, load) = (dirs.clone(), Arc::clone(&self.load));
        std::thread::spawn(move || {
            let _ = tx.send(ask(&dirs, &load));
        });
        done
    }
}

/// The window for a request, and its answer carried out. What it asks about is held first: a
/// daemon that stops with it open leaves it unanswered. Nothing is asked with nothing new to ask,
/// or while a source cannot be used.
fn ask(dirs: &Dirs, load: &Load) -> Done {
    let held = || -> anyhow::Result<Option<Waiting>> {
        // Said, or a source only the daemon cannot use stops every check with no word.
        let sources = load(dirs).map_err(|why| anyhow::anyhow!(why.join("; ")))?;
        let waiting = compare(&dirs.data, &sources)?;
        Ok(hold(&dirs.data, &waiting)?.then_some(waiting))
    };
    let waiting = match held() {
        Ok(Some(waiting)) => waiting,
        nothing => {
            return Done {
                release: false,
                did: nothing.map(drop),
            };
        }
    };
    let (title, text, yes) = window(&waiting);
    let text = &text;
    let did = dialog::ask(&Ask::Confirm { title, text, yes })
        .map_err(anyhow::Error::from)
        .and_then(|answer| answered(dirs, load, &waiting, answer));
    ended(&dirs.data, did)
}

/// How a question that was held ended. A failed one is released here, since a daemon that starts
/// over drops the turn that would; it is owed to the turn only where this fails.
fn ended(data: &Path, did: anyhow::Result<()>) -> Done {
    Done {
        release: did.is_err() && release(data).is_err(),
        did,
    }
}

/// Acts on a window's answer. A no leaves the set held. An error is a yes that was not carried
/// out, or a no that could not be held, and after either nothing may stay held.
fn answered(dirs: &Dirs, load: &Load, waiting: &Waiting, answer: Answer) -> anyhow::Result<()> {
    if answer == Answer::No {
        // `accept`, run while the window was open, let go of the set.
        hold(&dirs.data, waiting)?;
        return Ok(());
    }
    // As the sources are now: a name put back since is not forgotten.
    let sources = load(dirs).map_err(|why| anyhow::anyhow!(why.join("; ")))?;
    Ok(accept(&dirs.data, waiting, &sources)?)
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
        let (lost, done) = mpsc::channel();
        drop(lost);
        let mut daemon = Turn {
            asking: Some(done),
            ..Turn::default()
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

    /// The load is let go only once the step has returned: a step that loads by itself hangs here,
    /// and the test runner ends it.
    #[test]
    fn a_step_does_not_wait_for_the_sources_to_load() {
        let (_home, dirs, _) = one_gone();
        leave_request(&dirs.data).unwrap();
        let (go, gate) = mpsc::channel::<()>();
        let (tell, told) = mpsc::channel();
        let gate = std::sync::Mutex::new(gate);
        let mut daemon = Turn {
            load: Arc::new(move |_: &Dirs| {
                let freed = gate.lock().unwrap().recv();
                tell.send(freed.is_ok()).unwrap();
                // No source to use, so no window.
                Err(Vec::new())
            }),
            ..Turn::default()
        };
        daemon.step(&dirs, false, true).unwrap();
        assert!(daemon.is_asking());
        let _ = go.send(());
        assert!(told.recv().unwrap(), "the step waited for the load");
    }

    /// So the daemon loads no source for it, at any number of checks.
    #[test]
    fn a_check_leaves_no_request_for_a_set_already_held() {
        let (_home, dirs, waiting) = one_gone();
        let sources = usable(&dirs.config, &dirs.data).unwrap();
        assert!(hold(&dirs.data, &waiting).unwrap());
        assert_eq!(gate(&dirs.data, &sources), Err(GONE));
        assert!(!requested(&dirs.data));
        release(&dirs.data).unwrap();
        assert_eq!(gate(&dirs.data, &sources), Err(GONE));
        assert!(requested(&dirs.data));
    }

    #[test]
    fn status_says_how_to_be_asked_again_only_of_a_held_set() {
        let (_home, dirs, waiting) = one_gone();
        let sources = usable(&dirs.config, &dirs.data).unwrap();
        let line = || memory_line(&dirs.data, &sources).unwrap().0;
        assert!(!line().contains("brain names accept"), "{}", line());
        assert!(hold(&dirs.data, &waiting).unwrap());
        assert!(
            line().contains("`brain names accept` asks again"),
            "{}",
            line()
        );
    }

    #[test]
    fn a_request_waits_while_a_set_is_still_to_release() {
        let (_home, dirs, _) = one_gone();
        leave_request(&dirs.data).unwrap();
        // A folder where the lock file goes stops the release.
        let lock = dirs.data.join("names-seen.lock");
        remove(&lock).unwrap();
        create_dir_private(&lock).unwrap();
        let mut daemon = Turn {
            owed: true,
            ..Turn::default()
        };
        daemon.step(&dirs, false, false).unwrap();
        assert!(requested(&dirs.data));
    }

    #[test]
    fn a_source_only_the_daemon_cannot_use_is_said() {
        let (_home, dirs, _) = one_gone();
        leave_request(&dirs.data).unwrap();
        let mut daemon = Turn {
            load: Arc::new(|_: &Dirs| Err(vec!["a source is shut".into()])),
            ..Turn::default()
        };
        daemon.step(&dirs, false, true).unwrap();
        let done = daemon.asking.take().unwrap().recv().unwrap();
        assert_eq!(done.did.unwrap_err().to_string(), "a source is shut");
    }

    #[test]
    fn a_no_holds_a_set_that_accept_let_go_of_meanwhile() {
        let (_home, dirs, waiting) = one_gone();
        assert!(hold(&dirs.data, &waiting).unwrap());
        release(&dirs.data).unwrap();
        let load = Turn::default().load;
        answered(&dirs, &load, &waiting, Answer::No).unwrap();
        assert!(held(&dirs.data, &waiting).unwrap());
    }

    /// A step that waits for the lock hangs here, and the test runner ends it.
    #[test]
    fn an_owed_release_does_not_wait_for_the_lock() {
        let (_home, dirs, _) = one_gone();
        let lock = brain_platform::fs::Lock::acquire(&dirs.data.join("names-seen.lock")).unwrap();
        let (tell, told) = mpsc::channel();
        std::thread::spawn(move || {
            let mut daemon = Turn {
                owed: true,
                ..Turn::default()
            };
            daemon.step(&dirs, false, false).unwrap();
            tell.send(daemon.owed).unwrap();
        });
        let owed = told.recv();
        drop(lock);
        assert_eq!(owed, Ok(true), "the step waited for the lock");
    }

    #[test]
    fn a_question_that_failed_is_released_where_it_ran() {
        let (_home, dirs, waiting) = one_gone();
        assert!(hold(&dirs.data, &waiting).unwrap());
        let done = ended(&dirs.data, Err(anyhow::anyhow!("no")));
        assert!(!done.release);
        assert!(!held(&dirs.data, &waiting).unwrap());
    }

    /// A folder no system can look in: whether it holds `names.toml` cannot be told. A path below
    /// a file would not do, as Windows calls that not found.
    #[test]
    fn status_does_not_take_sources_it_cannot_look_for_as_none() {
        let home = tempfile::tempdir().unwrap();
        let lines = status_lines(&home.path().join("config\0"), &home.path().join("data"));
        assert_eq!(lines.len(), 1, "{lines:?}");
    }
}
