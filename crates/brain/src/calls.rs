//! What brain keeps of each tool call an AI makes, in the trace store: what was asked and how much
//! came back. No reply is kept, nor the words of a note being written. The notes a reply named are
//! the call's sources, so a note that is removed takes the calls that named it with it.

use std::collections::BTreeSet;
use std::fmt;
use std::io::{ErrorKind, Write};
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use brain_index::Index;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{denied_for_good, test_step, wait_at_gate};
use brain_reflex::TRACES;
use brain_reflex::trace::{Call, Error, Kind, Reply, Run, Store};
use jiff::Timestamp;
use rusqlite::ErrorCode;
use serde::Serializer;
use serde_json::{Value, json};

use crate::import::Archive;

/// The name a tool call's run goes under, among the hooks' and the memory passes'.
const RUN: &str = "mcp";

/// How long a reply waits for its own record: another writer holding the store is waited on for
/// five seconds, and a reply is not.
const WAIT: Duration = Duration::from_secs(1);

/// How long the server's exit waits for the queue, all of it: one try's wait for a held store,
/// and a second more.
const LAST_WAIT: Duration = Duration::from_secs(6);

/// How long a record tries the trace store again after it first would not open: a store busy
/// past its own wait, or an I/O error that passes. Once a record has used this up, each later one
/// gets a single try until an open succeeds. Under the exit's wait, so when a store fails at once
/// and stays that way, the record that uses this up is still said before the server goes, and so
/// are those queued behind it, at one quick try each. A store that stays busy is not: each try
/// waits the store's own five seconds, so the last try can end near ten seconds, past the exit's
/// wait, and the server goes saying only how many records were not written.
const AGAIN: Duration = Duration::from_secs(4);

/// The pause between tries of a store that would not open.
const PAUSE: Duration = Duration::from_millis(100);

/// The most characters an argument is kept with; longer is no question or name.
const LONGEST: usize = 2_000;

/// What is kept of words that are or become a note: how many there were.
fn count(text: &str) -> String {
    format!("{} characters", text.chars().count())
}

pub fn counted<S: Serializer>(text: &str, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&count(text))
}

pub fn counted_if_given<S: Serializer>(text: &Option<String>, s: S) -> Result<S::Ok, S::Error> {
    match text {
        Some(text) => counted(text, s),
        None => s.serialize_none(),
    }
}

/// Writes the records of calls on one thread, one at a time in the order sent, so calls are listed
/// in that order however long the store is busy.
pub struct Records {
    jobs: mpsc::Sender<Job>,
    /// Calls queued and not written: still waiting, or failed.
    unwritten: Arc<AtomicUsize>,
}

/// Given the writer's own note of whether a record has tried the store for all of `AGAIN` and no
/// open has succeeded since.
type Job = Box<dyn FnOnce(&mut bool) + Send>;

impl Records {
    pub fn start() -> std::io::Result<Records> {
        let (jobs, queue) = mpsc::channel::<Job>();
        thread::Builder::new().spawn(move || {
            let mut gave_up = false;
            for job in queue {
                // One record that panics costs itself, and the next is still written.
                let _ = panic::catch_unwind(AssertUnwindSafe(|| job(&mut gave_up)));
            }
        })?;
        Ok(Records {
            jobs,
            unwritten: Arc::default(),
        })
    }

    /// Queues `job`; what comes back hears when it has run. A job that panics ends the wait at
    /// once.
    fn queue(&self, job: impl FnOnce(&mut bool) + Send + 'static) -> mpsc::Receiver<()> {
        let (done, waiting) = mpsc::channel();
        // The writer lasts as long as `jobs`, so the send cannot fail.
        let _ = self.jobs.send(Box::new(move |gave_up| {
            job(gave_up);
            test_step(format_args!("record done"));
            let _ = done.send(());
        }));
        waiting
    }

    /// Records one call and the reply it got, waiting a moment for it. What cannot be written is
    /// said and never changes the reply.
    pub fn record(
        &self,
        data: &Path,
        door: &'static str,
        tool: &'static str,
        mut args: Value,
        reply: &str,
        failed: bool,
    ) {
        for (key, value) in args.as_object_mut().into_iter().flatten() {
            // A refused room or name may be anything, a note's words among them.
            let refused = failed && matches!(key.as_str(), "room" | "as" | "owes");
            if let Value::String(text) = value
                && (refused || text.chars().count() > LONGEST)
            {
                *value = count(text).into();
            }
        }
        let data = data.to_path_buf();
        let request = json!({ "door": door, "args": args });
        let response = json!({ "bytes": reply.len(), "error": failed });
        let sources = named(reply);
        let unwritten = Arc::clone(&self.unwritten);
        unwritten.fetch_add(1, Ordering::SeqCst);
        let written = self.queue(move |gave_up| {
            // A test that ends the server with a record still queued holds it here.
            wait_at_gate("BRAIN_TEST_RECORD_GATE");
            let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
            let mut call = Call::new(Kind::Tool, tool, &request);
            // Written with the request, so no row is ever without the notes a purge finds it by.
            call.sources = &sources;
            let store = match open(&data.join(TRACES), gave_up, Store::open) {
                Ok(store) => store,
                Err(e) => {
                    say(format_args!("this {tool} call was not traced: {e}"));
                    return;
                }
            };
            let mut run = Run::record(&store, RUN);
            // A recording run answers with what it was given, so there is nothing to read back.
            let _ = run.call(call, || Ok(Reply::new(response)));
            match run.finish() {
                Ok(()) => {
                    unwritten.fetch_sub(1, Ordering::SeqCst);
                }
                Err(e) => say(format_args!("this {tool} call was not traced: {e}")),
            }
        });
        let _ = written.recv_timeout(WAIT);
    }

    /// Waits for the records still queued, for one bounded time in all, and says how many calls
    /// were left unwritten. What it says is waited on for at most `SAID_WAIT`: the process is on
    /// its way out, and nothing must keep it from exiting.
    pub fn flush(&self) {
        let queued = self.queue(|_| {});
        test_step(format_args!("waiting for records"));
        let _ = queued.recv_timeout(last_wait(LAST_WAIT));
        let left = self.unwritten.load(Ordering::SeqCst);
        if left > 0 {
            say(format_args!("call records not written: {left}"));
        }
    }
}

/// How long a process on its way out waits for a line it says to be written.
pub const SAID_WAIT: Duration = Duration::from_secs(1);

/// How long a server on its way out waits for what it still has to do, `most`. A test that is not
/// about that bound names a longer one, so a slow computer never runs into it.
pub fn last_wait(most: Duration) -> Duration {
    crate::daemon::test_ms("BRAIN_TEST_LAST_WAITS_MS").unwrap_or(most)
}

/// Writes `line` to stderr on the saying thread, waiting at most `wait` for it. Stderr can be a
/// pipe that another process holds and nothing drains, and a write that never returns must not
/// keep a process from ending. One thread says every line, so a stderr that never drains holds
/// that one alone, and while a line it was given has outlasted its wait nothing more is given it:
/// it is said nothing, at once.
pub fn say_unheld(line: String, wait: Duration) {
    if let Some(sayer) = sayer() {
        sayer.say(line, wait, || {});
    }
}

/// The thread that writes what `say_unheld` is given, and what it owes.
struct Sayer {
    lines: mpsc::Sender<(String, mpsc::Sender<()>)>,
    owes: Arc<Mutex<Owed>>,
}

/// What the saying thread has been given and not written, and whether a line it was given has
/// outlasted its wait. Only the thread says it is no longer stuck, once it owes nothing: a line
/// written while another is still held does not free it.
#[derive(Default)]
struct Owed {
    lines: usize,
    stuck: bool,
}

impl Sayer {
    /// Starts the thread, which writes each line to `out`.
    fn start(mut out: impl Write + Send + 'static) -> Option<Sayer> {
        let (lines, given) = mpsc::channel::<(String, mpsc::Sender<()>)>();
        let owes = Arc::new(Mutex::new(Owed::default()));
        let paid = Arc::clone(&owes);
        thread::Builder::new()
            .name("saying".into())
            .spawn(move || {
                for (line, said) in given {
                    wait_at_gate("BRAIN_TEST_SAYING_GATE");
                    let _ = writeln!(out, "{line}");
                    let mut owed = paid.lock().unwrap_or_else(PoisonError::into_inner);
                    owed.lines -= 1;
                    if owed.lines == 0 {
                        owed.stuck = false;
                    }
                    let _ = said.send(());
                    drop(owed);
                }
            })
            .ok()?;
        Some(Sayer { lines, owes })
    }

    fn owed(&self) -> std::sync::MutexGuard<'_, Owed> {
        self.owes.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Gives the thread `line` and waits at most `wait` for it, running `timed_out` once that wait
    /// has run out.
    fn say(&self, line: String, wait: Duration, timed_out: impl FnOnce()) {
        let mut owed = self.owed();
        if owed.stuck {
            return;
        }
        let (said, written) = mpsc::channel();
        if self.lines.send((line, said)).is_err() {
            return;
        }
        owed.lines += 1;
        drop(owed);
        test_step(format_args!("waiting for a line"));
        if written.recv_timeout(wait).is_err() {
            timed_out();
            let mut owed = self.owed();
            // Written in the meantime, as the thread says under the lock, it was not held.
            if written.try_recv().is_err() {
                owed.stuck = true;
            }
        }
    }
}

/// The saying thread, started at the first line said. One that would not start is tried again
/// at the next line, so a process briefly at its thread limit still says what comes later.
fn sayer() -> Option<&'static Sayer> {
    static SAYER: Started<Sayer> = Started::new();
    SAYER.get_or_try(|| Sayer::start(std::io::stderr()))
}

/// A value made once it can be: unlike `OnceLock`, a make that fails is not kept, and the next
/// ask makes it again.
struct Started<T: 'static>(Mutex<Option<&'static T>>);

impl<T> Started<T> {
    const fn new() -> Self {
        Started(Mutex::new(None))
    }

    fn get_or_try(&self, make: impl FnOnce() -> Option<T>) -> Option<&'static T> {
        let mut made = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if made.is_none() {
            *made = make().map(|value| &*Box::leak(Box::new(value)));
        }
        *made
    }
}

/// Says one of this module's lines, held by no full stderr and no reason to panic on a closed one.
fn say(what: fmt::Arguments) {
    say_unheld(format!("brain: {what}"), SAID_WAIT);
}

/// The trace store at `path`, tried again for a bounded time when it will not open, or tried once
/// while `gave_up` says an earlier record had all that time. No try starts once `AGAIN` is over.
fn open<T>(
    path: &Path,
    gave_up: &mut bool,
    mut attempt: impl FnMut(&Path) -> Result<T, Error>,
) -> Result<T, Error> {
    let mut failed = None;
    loop {
        let e = match attempt(path) {
            Ok(store) => {
                *gave_up = false;
                return Ok(store);
            }
            Err(e) => e,
        };
        if *gave_up || path.is_dir() || lasts(&e) {
            return Err(e);
        }
        let since = *failed.get_or_insert_with(Instant::now);
        if since.elapsed() + PAUSE >= AGAIN {
            *gave_up = true;
            return Err(e);
        }
        thread::sleep(PAUSE);
    }
}

/// Whether waiting changes nothing about why the store would not open. Anything not known to last
/// is taken as passing: a busy store, a disk error, a full disk.
fn lasts(e: &Error) -> bool {
    match e {
        Error::Link(_) | Error::Newer(_) => true,
        // No folder to hold it or a file in the folder's place, no plain file in its own place, or
        // a disk that takes no writes.
        Error::Io(e) => {
            denied_for_good(e)
                || matches!(
                    e.kind(),
                    ErrorKind::NotFound
                        | ErrorKind::NotADirectory
                        | ErrorKind::InvalidInput
                        | ErrorKind::ReadOnlyFilesystem
                )
        }
        Error::Sqlite(e) => matches!(
            e.sqlite_error_code(),
            Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)
        ),
        _ => false,
    }
}

/// The notes, posts and past sessions a reply named, as a purge knows them. Their own text is
/// escaped, so only brain's own elements read like this.
fn named(reply: &str) -> Vec<String> {
    let sessions = reply
        .split("<session id=\"")
        .skip(1)
        .filter_map(|rest| Some(format!("session:{}", rest.split_once('"')?.0)));
    // A set: one reply can name one note twice, as due and as left open.
    let ids: BTreeSet<uuid::Uuid> = ["<note id=\"", "<post id=\""]
        .into_iter()
        .flat_map(|tag| reply.split(tag).skip(1))
        .filter_map(|rest| rest.get(..36)?.parse().ok())
        .collect();
    let sessions: BTreeSet<String> = sessions.collect();
    let notes = ids.iter().map(|id| format!("note:{id}"));
    notes.chain(sessions).collect()
}

/// The last `n` tool calls recorded, newest first, each saying which of its notes are archived.
pub fn last(dirs: &Dirs, n: usize) -> anyhow::Result<Vec<Value>> {
    let path = dirs.data.join(TRACES);
    // Opening would make the file.
    if !path.exists() {
        return Ok(Vec::new());
    }
    let store = Store::open(&path)?;
    let archive = Archive::load(dirs)?;
    let index = Index::open(&dirs.data)?;
    // Archived: set aside by brain and held by no note now.
    let archived = |id: &str| -> anyhow::Result<bool> {
        Ok(match uuid::Uuid::parse_str(id) {
            Ok(uuid) if archive.names(id) => index.path_of(&uuid)?.is_none(),
            _ => false,
        })
    };
    let mut out = Vec::new();
    for run in store.runs()?.iter().filter(|r| r.name == RUN) {
        if out.len() == n {
            break;
        }
        let at = Timestamp::from_nanosecond(run.started_ns.into())?;
        // A prune or a purge may take a run while the list is read.
        let spans = match store.spans(&run.id) {
            Err(Error::NoSuchRun) => continue,
            spans => spans?,
        };
        // One call to a run; a run cut short before it holds none.
        for span in spans {
            let request = span.request.unwrap_or_default();
            let response = span.response.unwrap_or_default();
            let notes: Vec<&str> = span
                .sources
                .iter()
                .filter_map(|s| s.strip_prefix("note:"))
                .collect();
            let mut aside = Vec::new();
            for id in &notes {
                if archived(id)? {
                    aside.push(*id);
                }
            }
            out.push(json!({
                "at": at.strftime("%Y-%m-%dT%H:%M:%SZ").to_string(),
                "door": request["door"],
                "tool": span.name,
                "args": request["args"],
                "reply_bytes": response["bytes"],
                "error": response["error"],
                "notes": notes,
                "archived": aside,
            }));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::io::{self, ErrorKind, Read};
    use std::path::Path;
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, mpsc};
    use std::thread;
    use std::time::Duration;

    use serde_json::json;

    use super::{
        AGAIN, Error, PAUSE, Records, Sayer, Started, Store, TRACES, denied_for_good, lasts, open,
    };

    /// A stderr that holds each line until the test lets it go, saying which line it holds.
    struct Gate {
        holds: mpsc::Sender<String>,
        let_go: Arc<Mutex<mpsc::Receiver<()>>>,
        line_start: bool,
    }

    impl std::io::Write for Gate {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if self.line_start {
                let _ = self.holds.send(String::from_utf8_lossy(buf).into_owned());
                let _ = self.let_go.lock().unwrap().recv();
            }
            self.line_start = buf.ends_with(b"\n");
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// A sayer writing to a `Gate`, what the gate says it holds, and what lets a line go.
    fn gated() -> (
        Arc<Sayer>,
        Arc<Mutex<mpsc::Receiver<String>>>,
        mpsc::Sender<()>,
    ) {
        let (holds, held) = mpsc::channel();
        let (go, let_go) = mpsc::channel();
        let gate = Gate {
            holds,
            let_go: Arc::new(Mutex::new(let_go)),
            line_start: true,
        };
        let sayer = Arc::new(Sayer::start(gate).unwrap());
        (sayer, Arc::new(Mutex::new(held)), go)
    }

    const WAIT: Duration = Duration::from_millis(50);

    /// A line written while a later one is still held leaves the sayer stuck: the later one has
    /// outlasted its wait too.
    #[test]
    fn a_line_written_while_another_is_held_leaves_the_sayer_stuck() {
        let (sayer, held, go) = gated();
        let (two_gave_up, one_waits) = mpsc::channel();
        let one = {
            let sayer = Arc::clone(&sayer);
            // Both lines are given before either gives up.
            thread::spawn(move || {
                sayer.say("one".into(), WAIT, move || one_waits.recv().unwrap());
            })
        };
        assert_eq!(held.lock().unwrap().recv().unwrap(), "one");
        sayer.say("two".into(), WAIT, move || two_gave_up.send(()).unwrap());
        one.join().unwrap();
        assert!(sayer.owed().stuck);
        go.send(()).unwrap();
        assert_eq!(held.lock().unwrap().recv().unwrap(), "two");
        assert!(sayer.owed().stuck, "freed with a line still held");
    }

    /// A caller whose line was written after its wait ran out does not free a sayer that a later
    /// line holds.
    #[test]
    fn a_line_written_late_does_not_free_a_sayer_held_by_the_next() {
        let (sayer, held, go) = gated();
        let (two_gave_up, one_waits) = mpsc::channel();
        let one = {
            let (sayer, held, go) = (Arc::clone(&sayer), Arc::clone(&held), go.clone());
            thread::spawn(move || {
                sayer.say("one".into(), WAIT, move || {
                    one_waits.recv().unwrap();
                    // Line one is written, and the thread is held by line two.
                    go.send(()).unwrap();
                    assert_eq!(held.lock().unwrap().recv().unwrap(), "two");
                });
            })
        };
        assert_eq!(held.lock().unwrap().recv().unwrap(), "one");
        sayer.say("two".into(), WAIT, || {});
        assert!(sayer.owed().stuck);
        two_gave_up.send(()).unwrap();
        one.join().unwrap();
        assert!(sayer.owed().stuck, "freed by a line written late");
        drop(go);
    }

    /// A make that failed is tried again at the next ask, and one that worked is kept.
    #[test]
    fn a_failed_start_is_tried_again() {
        let started: Started<u8> = Started::new();
        assert_eq!(started.get_or_try(|| None), None);
        assert_eq!(started.get_or_try(|| Some(1)), Some(&1));
        assert_eq!(started.get_or_try(|| Some(2)), Some(&1));
    }

    /// An error that waiting may cure.
    fn passing() -> Error {
        Error::Io(ErrorKind::Interrupted.into())
    }

    #[test]
    fn a_record_that_panics_leaves_the_writer_for_the_next() {
        let records = Records::start().unwrap();
        let _ = records
            .queue(|_| panic!("a record that cannot be written"))
            .recv();
        assert!(records.queue(|_| {}).recv().is_ok());
    }

    /// A store given up on is tried once a record, and one that opens is worth the wait again.
    #[test]
    fn a_store_given_up_on_is_tried_once_until_it_opens() {
        let mut gave_up = true;
        let mut tries = 0;
        let shut = open(Path::new("none"), &mut gave_up, |_| {
            tries += 1;
            Err::<(), _>(passing())
        });
        assert!(shut.is_err());
        assert_eq!(tries, 1);
        assert!(gave_up);
        assert!(open(Path::new("none"), &mut gave_up, |_| Ok(())).is_ok());
        assert!(!gave_up);
    }

    /// A try that would start past `AGAIN` is not made: on a busy store it would wait five more
    /// seconds.
    #[test]
    fn no_try_starts_after_the_time_is_up() {
        let mut gave_up = false;
        let mut tries = 0;
        let shut = open(Path::new("none"), &mut gave_up, |_| {
            tries += 1;
            // The second try ends with less than a pause left. Slower, it ends with none.
            if tries == 2 {
                thread::sleep(AGAIN - PAUSE - PAUSE / 2);
            }
            Err::<(), _>(passing())
        });
        assert!(shut.is_err());
        assert_eq!(tries, 2);
        assert!(gave_up);
    }

    #[test]
    fn only_an_error_that_may_pass_is_waited_on() {
        let io = |kind: ErrorKind| Error::Io(kind.into());
        let sqlite = |code| {
            Error::Sqlite(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(code),
                None,
            ))
        };
        for e in [
            Error::Link("traces.db".into()),
            Error::Newer(99),
            io(ErrorKind::NotFound),
            io(ErrorKind::NotADirectory),
            io(ErrorKind::InvalidInput),
            io(ErrorKind::ReadOnlyFilesystem),
            sqlite(rusqlite::ffi::SQLITE_NOTADB),
            sqlite(rusqlite::ffi::SQLITE_CORRUPT),
        ] {
            assert!(lasts(&e), "{e}");
        }
        for e in [
            io(ErrorKind::Interrupted),
            io(ErrorKind::StorageFull),
            sqlite(rusqlite::ffi::SQLITE_BUSY),
            sqlite(rusqlite::ffi::SQLITE_LOCKED),
            sqlite(rusqlite::ffi::SQLITE_IOERR),
            sqlite(rusqlite::ffi::SQLITE_CANTOPEN),
        ] {
            assert!(!lasts(&e), "{e}");
        }
        // Which way that goes on each system is held in `brain-platform`.
        let denied = ErrorKind::PermissionDenied;
        assert_eq!(lasts(&io(denied)), denied_for_good(&denied.into()));
    }

    /// A plain file in the data folder's place stays one, so its store is tried once.
    #[test]
    fn a_file_in_the_data_folders_place_is_not_tried_again() {
        // A plain file every run has.
        let file = std::env::current_exe().unwrap();
        let mut tries = 0;
        let shut = open(&file.join(TRACES), &mut false, |path| {
            tries += 1;
            Store::open(path)
        });
        assert!(shut.is_err());
        assert_eq!(tries, 1);
    }

    /// Set for the child by the test that starts it. Without it the child does nothing, so a run
    /// of every ignored test keeps its panic hook and its process.
    const CHILD: &str = "BRAIN_TEST_CLOSED_STDERR";

    /// How the child exits when no record panicked: no code a test run ends with by itself, so a
    /// child that ran no test is not taken for one.
    const NO_PANIC: i32 = 42;

    /// The server a quit client leaves: exits 3 if a record that cannot be written panicked.
    #[test]
    #[ignore = "run by a_record_that_fails_with_stderr_closed_does_not_panic"]
    fn a_closed_stderr_child() {
        if std::env::var_os(CHILD).is_none() {
            return;
        }
        static PANICKED: AtomicBool = AtomicBool::new(false);
        // Until the other end of stderr is closed.
        io::stdin().read_to_end(&mut Vec::new()).unwrap();
        std::panic::set_hook(Box::new(|_| PANICKED.store(true, Ordering::SeqCst)));
        let records = Records::start().unwrap();
        // No folder to hold the store, so it will not open.
        let data = Path::new("no such folder");
        records.record(data, "claude_code", "due", json!({}), "", false);
        records.flush();
        std::process::exit(if PANICKED.load(Ordering::SeqCst) {
            3
        } else {
            NO_PANIC
        });
    }

    #[test]
    fn a_record_that_fails_with_stderr_closed_does_not_panic() {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["calls::tests::a_closed_stderr_child", "--exact"])
            .args(["--ignored", "--nocapture"])
            .env(CHILD, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        drop(child.stderr.take());
        drop(child.stdin.take());
        assert_eq!(child.wait().unwrap().code(), Some(NO_PANIC));
    }
}
