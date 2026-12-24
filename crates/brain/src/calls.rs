//! What brain keeps of each tool call an AI makes, in the trace store: what was asked and how much
//! came back. No reply is kept, nor the words of a note being written. The notes a reply named are
//! the call's sources, so a note that is removed takes the calls that named it with it.

use std::collections::BTreeSet;
use std::io::Write;
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread;
use std::time::Duration;

use brain_index::Index;
use brain_platform::dirs::Dirs;
use brain_reflex::TRACES;
use brain_reflex::trace::{Call, Error, Kind, Reply, Store};
use jiff::Timestamp;
use serde::Serializer;
use serde_json::{Value, json};

use crate::import::Archive;

/// The name a tool call's run goes under, among the hooks' and the memory passes'.
const RUN: &str = "mcp";

/// How long a reply waits for its own record: another writer holding the store is waited on for
/// five seconds, and a reply is not.
const WAIT: Duration = Duration::from_secs(1);

/// How long the server's exit waits for the queue, all of it: one record's own wait for a held
/// store, and a second more.
const LAST_WAIT: Duration = Duration::from_secs(6);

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

type Job = Box<dyn FnOnce() + Send>;

impl Records {
    pub fn start() -> std::io::Result<Records> {
        let (jobs, queue) = mpsc::channel::<Job>();
        thread::Builder::new().spawn(move || {
            for job in queue {
                // One record that panics costs itself, and the next is still written.
                let _ = panic::catch_unwind(AssertUnwindSafe(job));
            }
        })?;
        Ok(Records {
            jobs,
            unwritten: Arc::default(),
        })
    }

    /// Queues `job`; what comes back hears when it has run. A job that panics ends the wait at
    /// once.
    fn queue(&self, job: impl FnOnce() + Send + 'static) -> mpsc::Receiver<()> {
        let (done, waiting) = mpsc::channel();
        // The writer lasts as long as `jobs`, so the send cannot fail.
        let _ = self.jobs.send(Box::new(move || {
            job();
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
        let written = self.queue(move || {
            let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
            let mut call = Call::new(Kind::Tool, tool, &request);
            // Written with the request, so no row is ever without the notes a purge finds it by.
            call.sources = &sources;
            // Each line said from a thread of its own: a full stderr must not hold the records
            // after this one, and a closed one must not panic.
            let say = |line: String| say_unheld(line, SAID_WAIT);
            let mut run = brain_reflex::record_saying(&data, RUN, say);
            // A recording run answers with what it was given, so there is nothing to read back.
            let _ = run.call(call, || Ok(Reply::new(response)));
            // A store that would not open gives a run that records nothing and finishes well.
            let recording = run.id().is_some();
            match run.finish() {
                Ok(()) if recording => {
                    unwritten.fetch_sub(1, Ordering::SeqCst);
                }
                Ok(()) => {}
                Err(e) => say(format!("brain: this {tool} call was not traced: {e}")),
            }
        });
        let _ = written.recv_timeout(WAIT);
    }

    /// Waits for the records still queued, for one bounded time in all, and says how many calls
    /// were left unwritten. What it says is waited on for at most `SAID_WAIT`: the process is on
    /// its way out, and nothing must keep it from exiting.
    pub fn flush_unheld(&self) {
        if let Some(line) = self.wait() {
            say_unheld(line, SAID_WAIT);
        }
    }

    /// Waits for the records still queued, and what to say of those left unwritten.
    fn wait(&self) -> Option<String> {
        let _ = self.queue(|| {}).recv_timeout(LAST_WAIT);
        let left = self.unwritten.load(Ordering::SeqCst);
        (left > 0).then(|| format!("brain: call records not written: {left}"))
    }
}

/// How long a process on its way out waits for a line it says to be written.
pub const SAID_WAIT: Duration = Duration::from_secs(1);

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
    /// Starts the thread, which writes each line to `out`, after `pause` when there is one.
    fn start(mut out: impl Write + Send + 'static, pause: Option<Duration>) -> Option<Sayer> {
        let (lines, given) = mpsc::channel::<(String, mpsc::Sender<()>)>();
        let owes = Arc::new(Mutex::new(Owed::default()));
        let paid = Arc::clone(&owes);
        thread::Builder::new()
            .name("saying".into())
            .spawn(move || {
                for (line, said) in given {
                    if let Some(pause) = pause {
                        thread::sleep(pause);
                    }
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
    SAYER.get_or_try(|| {
        let pause = crate::daemon::test_ms("BRAIN_TEST_SAYING_PAUSE_MS");
        Sayer::start(std::io::stderr(), pause)
    })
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
    use std::sync::{Arc, Mutex, mpsc};
    use std::thread;
    use std::time::Duration;

    use super::{Records, Sayer, Started};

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
        let sayer = Arc::new(Sayer::start(gate, None).unwrap());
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

    #[test]
    fn a_record_that_panics_leaves_the_writer_for_the_next() {
        let records = Records::start().unwrap();
        let _ = records
            .queue(|| panic!("a record that cannot be written"))
            .recv();
        assert!(records.queue(|| {}).recv().is_ok());
    }
}
