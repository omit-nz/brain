//! What brain keeps of each tool call an AI makes, in the trace store: what was asked and how much
//! came back. No reply is kept, nor the words of a note being written. The notes a reply named are
//! the call's sources, so a note that is removed takes the calls that named it with it.

use std::collections::BTreeSet;
use std::io::Write;
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use brain_index::Index;
use brain_platform::dirs::Dirs;
use brain_reflex::TRACES;
use brain_reflex::trace::{Call, Error, Kind, Reply, Run, Store};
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
    /// Whether a record has tried the store for all of `AGAIN` and no open has succeeded since.
    gave_up: Arc<AtomicBool>,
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
            gave_up: Arc::default(),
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
        let gave_up = Arc::clone(&self.gave_up);
        let written = self.queue(move || {
            let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
            let mut call = Call::new(Kind::Tool, tool, &request);
            // Written with the request, so no row is ever without the notes a purge finds it by.
            call.sources = &sources;
            let store = match open(&data, &gave_up) {
                Ok(store) => store,
                Err(e) => {
                    eprintln!("brain: this {tool} call was not traced: {e}");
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
                Err(e) => eprintln!("brain: this {tool} call was not traced: {e}"),
            }
        });
        let _ = written.recv_timeout(WAIT);
    }

    /// Waits for the records still queued, for one bounded time in all, and says how many calls
    /// were left unwritten.
    pub fn flush(&self) {
        let _ = self.queue(|| {}).recv_timeout(LAST_WAIT);
        let left = self.unwritten.load(Ordering::SeqCst);
        if left > 0 {
            // A client that has quit may have closed stderr, which is no reason to panic.
            let _ = writeln!(std::io::stderr(), "brain: call records not written: {left}");
        }
    }
}

/// The trace store in `data`, tried again for a bounded time when it will not open, or tried once
/// while `gave_up` says an earlier record had all that time. A link or a newer release's file is
/// not tried again: waiting does not change either.
fn open(data: &Path, gave_up: &AtomicBool) -> Result<Store, Error> {
    let path = data.join(TRACES);
    let mut failed = None;
    loop {
        let e = match Store::open(&path) {
            Ok(store) => {
                gave_up.store(false, Ordering::SeqCst);
                return Ok(store);
            }
            Err(e) => e,
        };
        if matches!(e, Error::Link(_) | Error::Newer(_)) || gave_up.load(Ordering::SeqCst) {
            return Err(e);
        }
        let since = *failed.get_or_insert_with(Instant::now);
        if since.elapsed() >= AGAIN {
            gave_up.store(true, Ordering::SeqCst);
            return Err(e);
        }
        thread::sleep(PAUSE);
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
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Instant;

    use super::{AGAIN, Records, open};

    #[test]
    fn a_record_that_panics_leaves_the_writer_for_the_next() {
        let records = Records::start().unwrap();
        let _ = records
            .queue(|| panic!("a record that cannot be written"))
            .recv();
        assert!(records.queue(|| {}).recv().is_ok());
    }

    /// A store given up on is tried once a record, and one that opens is worth the wait again.
    #[test]
    fn a_store_given_up_on_is_tried_once_until_it_opens() {
        let data = tempfile::tempdir().unwrap();
        let gave_up = AtomicBool::new(true);
        let asked = Instant::now();
        // No folder to hold it, so it will not open.
        assert!(open(&data.path().join("missing"), &gave_up).is_err());
        assert!(asked.elapsed() < AGAIN, "{:?}", asked.elapsed());
        assert!(gave_up.load(Ordering::SeqCst));
        assert!(open(data.path(), &gave_up).is_ok());
        assert!(!gave_up.load(Ordering::SeqCst));
    }
}
