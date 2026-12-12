//! What brain keeps of each tool call an AI makes, in the trace store: what was asked and how much
//! came back. No reply is kept, nor the words of a note being written. The notes a reply named are
//! the call's sources, so a note that is removed takes the calls that named it with it.

use std::collections::BTreeSet;
use std::io::Write;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use brain_index::Index;
use brain_platform::clock::{Clock, SystemClock};
use brain_platform::dirs::Dirs;
use brain_platform::fs::{FileId, file_id};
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

/// How long the server's exit waits for the queue, all of it: one record's own wait for a held
/// store, and a second more.
const LAST_WAIT: Duration = Duration::from_secs(6);

/// How often the held store is pruned again. Opening a store prunes it, and a server that stays up
/// for days must not keep calls past their age.
const PRUNE_EVERY: Duration = Duration::from_secs(24 * 60 * 60);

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

/// The trace store the writer keeps between calls, so a call pays for its own record and not for
/// the open's migration check, prune and log checkpoint.
struct HeldStore {
    path: PathBuf,
    file_id: Option<FileId>,
    store: Store,
    next_prune: Instant,
}

impl HeldStore {
    /// Whether the file at `path`, whose id is `id`, is still the one this store holds: one
    /// removed or replaced since is not, and a call recorded through the old handle would go
    /// nowhere. Where a file system gives no ids, a replacement is told only by being empty.
    fn is_the_file_at(&self, path: &Path, id: Option<FileId>) -> bool {
        self.path == path
            && self.file_id == id
            && std::fs::symlink_metadata(path)
                .is_ok_and(|meta| meta.file_type().is_file() && meta.len() > 0)
    }
}

/// The writer's store, held open and idle between calls so a purge can still truncate its log.
struct CachedTraces {
    cached: Option<HeldStore>,
    prune_every: Duration,
    #[cfg(test)]
    opens: usize,
    #[cfg(test)]
    prune_tries: usize,
}

impl CachedTraces {
    fn with_prune_every(prune_every: Duration) -> Self {
        Self {
            cached: None,
            prune_every,
            #[cfg(test)]
            opens: 0,
            #[cfg(test)]
            prune_tries: 0,
        }
    }

    /// Closes the store, so its log is cleaned up and a file can be removed.
    fn clear(&mut self) {
        self.cached = None;
    }

    /// Takes the result of a prune of the held store. A prune that fails never costs the call
    /// being recorded, and is not tried again until the next interval.
    fn finish_prune(&mut self, pruned: Result<usize, Error>) {
        #[cfg(test)]
        {
            self.prune_tries += 1;
        }
        if let Some(held) = &mut self.cached {
            held.next_prune = Instant::now() + self.prune_every;
        }
        if let Err(e) = pruned {
            eprintln!("brain: trace store prune failed: {e}");
            if is_stale_store_error(&e) {
                self.clear();
            }
        }
    }

    /// The held store, opened if there is none or the file is no longer the one it holds, and
    /// pruned when its interval is up.
    fn open_at(&mut self, path: &Path, now: SystemTime) -> Result<&Store, Error> {
        let id = file_id(path).ok().flatten();
        let live = self
            .cached
            .as_ref()
            .is_some_and(|h| h.is_the_file_at(path, id));
        if !live {
            // Dropped before the new open, so closing the old handle cannot take the new log.
            self.cached = None;
        } else if let Some(held) = &self.cached
            && Instant::now() >= held.next_prune
        {
            let pruned = held.store.prune(now);
            self.finish_prune(pruned);
        }
        if self.cached.is_none() {
            let store = Store::open(path)?;
            #[cfg(test)]
            {
                self.opens += 1;
                self.prune_tries += 1;
            }
            self.cached = Some(HeldStore {
                path: path.to_path_buf(),
                file_id: file_id(path).ok().flatten(),
                store,
                next_prune: Instant::now() + self.prune_every,
            });
        }
        match &self.cached {
            Some(held) => Ok(&held.store),
            None => unreachable!("opened above"),
        }
    }

    fn record_at(&mut self, path: &Path, name: &str, now: SystemTime) -> Result<Run, Error> {
        self.open_at(path, now)
            .map(|store| Run::record(store, name))
    }
}

/// Whether an error says the store's file is gone or replaced, as contention and a refused write
/// do not.
fn is_stale_store_error(err: &Error) -> bool {
    match err {
        Error::Io(_) => true,
        Error::Sqlite(rusqlite::Error::SqliteFailure(e, message)) => match e.code {
            ErrorCode::CannotOpen | ErrorCode::NotADatabase => true,
            ErrorCode::ReadOnly => e.extended_code == rusqlite::ffi::SQLITE_READONLY_DBMOVED,
            ErrorCode::Unknown => message
                .as_deref()
                .is_some_and(|m| m.contains("no such table")),
            _ => false,
        },
        _ => false,
    }
}

/// Writes the records of calls on one thread, one at a time in the order sent, so calls are listed
/// in that order however long the store is busy.
pub struct Records {
    jobs: mpsc::Sender<Job>,
    /// Calls queued and not written: still waiting, or failed.
    unwritten: Arc<AtomicUsize>,
}

type Job = Box<dyn FnOnce(&mut CachedTraces) + Send>;

impl Records {
    pub fn start() -> std::io::Result<Records> {
        Self::start_with(PRUNE_EVERY)
    }

    fn start_with(prune_every: Duration) -> std::io::Result<Records> {
        let (jobs, queue) = mpsc::channel::<Job>();
        thread::Builder::new().spawn(move || {
            let mut traces = CachedTraces::with_prune_every(prune_every);
            for job in queue {
                // One record that panics costs itself, and the next is still written.
                if panic::catch_unwind(AssertUnwindSafe(|| job(&mut traces))).is_err() {
                    traces.clear();
                }
            }
        })?;
        Ok(Records {
            jobs,
            unwritten: Arc::default(),
        })
    }

    /// Queues `job`; what comes back hears when it has run. A job that panics ends the wait at
    /// once.
    fn queue(&self, job: impl FnOnce(&mut CachedTraces) + Send + 'static) -> mpsc::Receiver<()> {
        let (done, waiting) = mpsc::channel();
        // The writer lasts as long as `jobs`, so the send cannot fail.
        let _ = self.jobs.send(Box::new(move |traces| {
            job(traces);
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
        let request = json!({ "door": door, "args": args });
        let response = json!({ "bytes": reply.len(), "error": failed });
        let now = SystemClock.now().into();
        self.write(data, tool, request, response, named(reply), now);
    }

    /// Queues the call's row and waits a moment for it. `now` is what the store's age limit is
    /// read against.
    fn write(
        &self,
        data: &Path,
        tool: &'static str,
        request: Value,
        response: Value,
        sources: Vec<String>,
        now: SystemTime,
    ) {
        let data = data.to_path_buf();
        let unwritten = Arc::clone(&self.unwritten);
        unwritten.fetch_add(1, Ordering::SeqCst);
        let written = self.queue(move |traces| {
            let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
            let mut call = Call::new(Kind::Tool, tool, &request);
            // Written with the request, so no row is ever without the notes a purge finds it by.
            call.sources = &sources;
            let mut run = match traces.record_at(&data.join(TRACES), RUN, now) {
                Ok(run) => run,
                Err(e) => {
                    eprintln!("brain: {RUN} is not traced: {e}");
                    return;
                }
            };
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
        let _ = self.queue(CachedTraces::clear).recv_timeout(LAST_WAIT);
        let left = self.unwritten.load(Ordering::SeqCst);
        if left > 0 {
            // A client that has quit may have closed stderr, which is no reason to panic.
            let _ = writeln!(std::io::stderr(), "brain: call records not written: {left}");
        }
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
impl Records {
    fn store_opens(&self) -> usize {
        self.read_counter(|traces| traces.opens)
    }

    fn store_prune_tries(&self) -> usize {
        self.read_counter(|traces| traces.prune_tries)
    }

    fn read_counter(&self, read: fn(&CachedTraces) -> usize) -> usize {
        let (tx, rx) = mpsc::channel();
        let _ = self.queue(move |traces| {
            let _ = tx.send(read(traces));
        });
        rx.recv().unwrap()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant, SystemTime};

    use brain_platform::clock::{Clock, SystemClock};
    use brain_platform::fs::{Privacy, create_dir_private, remove, write_atomic};
    use brain_reflex::TRACES;
    use brain_reflex::trace::{Call, Error, Kind, Reply, Store};
    use rusqlite::ffi;
    use serde_json::json;

    use super::*;

    fn at(secs: u64) -> Duration {
        Duration::from_secs(secs)
    }

    fn now() -> SystemTime {
        SystemClock.now().into()
    }

    /// One call of the same shape each time, recorded as of `now`.
    fn call_at(records: &Records, data: &Path, now: SystemTime) {
        let request = json!({ "door": "claude-code", "args": {} });
        let response = json!({ "bytes": 2, "error": false });
        records.write(data, "room_list", request, response, Vec::new(), now);
    }

    fn run_ids(path: &Path) -> Vec<String> {
        let runs = Store::open(path).unwrap().runs().unwrap();
        runs.into_iter().map(|run| run.id).collect()
    }

    fn sqlite(code: i32, message: Option<&str>) -> Error {
        let failure =
            rusqlite::Error::SqliteFailure(ffi::Error::new(code), message.map(Into::into));
        Error::Sqlite(failure)
    }

    #[test]
    fn a_record_that_panics_leaves_the_writer_for_the_next() {
        let records = Records::start().unwrap();
        let _ = records
            .queue(|_| panic!("a record that cannot be written"))
            .recv();
        assert!(records.queue(|_| {}).recv().is_ok());
    }

    #[test]
    fn a_record_that_panics_closes_the_held_store() {
        let dir = tempfile::tempdir().unwrap();
        let records = Records::start().unwrap();
        call_at(&records, dir.path(), now());
        let _ = records
            .queue(|_| panic!("a record that cannot be written"))
            .recv();
        call_at(&records, dir.path(), now());
        assert_eq!(records.store_opens(), 2);
    }

    #[test]
    fn the_exit_closes_the_held_store() {
        let dir = tempfile::tempdir().unwrap();
        let records = Records::start().unwrap();
        call_at(&records, dir.path(), now());
        records.flush();
        call_at(&records, dir.path(), now());
        assert_eq!(records.store_opens(), 2);
    }

    #[test]
    fn records_reuses_cached_trace_store_reprunes_on_schedule_and_recovers_after_unlink_or_zero_byte_replace()
     {
        let dir = tempfile::tempdir().unwrap();
        let traces_path = dir.path().join(TRACES);
        let t0 = now();
        let records = Records::start_with(at(3_600)).unwrap();
        for _ in 0..3 {
            call_at(&records, dir.path(), t0);
        }
        // Before the flush, so the store is still held.
        assert_eq!(records.store_opens(), 1);
        assert_eq!(records.store_prune_tries(), 1);
        assert_eq!(run_ids(&traces_path).len(), 3);
        assert_eq!(records.unwritten.load(Ordering::SeqCst), 0);

        // A file removed under the held store is made again, and its calls are not lost to the
        // old one. A system that cannot remove an open file is held where it is.
        let dir_alt = tempfile::tempdir().unwrap();
        let active_path = match remove(&traces_path) {
            Ok(()) => {
                for log in ["traces.db-wal", "traces.db-shm"] {
                    let _ = remove(&dir.path().join(log));
                }
                call_at(&records, dir.path(), t0);
                assert_eq!(records.store_opens(), 2);
                assert_eq!(run_ids(&traces_path).len(), 1);
                // Emptied the way a file system without file ids would show a new file. The log
                // goes first, or SQLite would recover its old frames onto the empty file.
                for log in ["traces.db-wal", "traces.db-shm"] {
                    let _ = remove(&dir.path().join(log));
                }
                write_atomic(dir.path(), Path::new(TRACES), b"", Privacy::Private).unwrap();
                call_at(&records, dir.path(), t0);
                assert_eq!(records.store_opens(), 3);
                assert_eq!(run_ids(&traces_path).len(), 1);
                traces_path.clone()
            }
            Err(e) => {
                assert_eq!(std::env::consts::FAMILY, "windows");
                assert!(
                    e.raw_os_error() == Some(32)
                        || e.kind() == std::io::ErrorKind::PermissionDenied,
                    "{e:?}"
                );
                call_at(&records, dir_alt.path(), t0);
                assert_eq!(records.store_opens(), 2);
                dir_alt.path().join(TRACES)
            }
        };
        records.flush();
        assert!(records.store_opens() >= 2);
        assert!(records.store_prune_tries() >= 2);
        // Closed by the flush, so a system that holds open files lets go of it.
        remove(&active_path).unwrap();

        // Pruned again when its interval is up, against the time given. A call is stamped by the
        // clock, not by `now`, so the third call sees the second's run as young.
        let dir_prune = tempfile::tempdir().unwrap();
        let prune_path = dir_prune.path().join(TRACES);
        let fast = Records::start_with(Duration::ZERO).unwrap();
        call_at(&fast, dir_prune.path(), t0);
        let run1 = run_ids(&prune_path).remove(0);
        call_at(&fast, dir_prune.path(), t0 + at(31 * 24 * 60 * 60));
        call_at(&fast, dir_prune.path(), t0);
        fast.flush();
        assert_eq!(fast.store_opens(), 1);
        assert_eq!(fast.store_prune_tries(), 3);
        let runs = run_ids(&prune_path);
        assert_eq!(runs.len(), 2);
        assert!(!runs.contains(&run1));
    }

    /// A store made and closed in `dir`, its file whole.
    fn a_store_file_in(dir: &Path) -> Vec<u8> {
        let records = Records::start().unwrap();
        call_at(&records, dir, now());
        records.flush();
        std::fs::read(dir.join(TRACES)).unwrap()
    }

    #[test]
    fn a_store_file_replaced_by_another_whole_one_is_opened_again() {
        let (dir, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let whole = a_store_file_in(other.path());
        let records = Records::start().unwrap();
        call_at(&records, dir.path(), now());
        // Windows refuses to replace a file SQLite holds open.
        if std::env::consts::FAMILY == "windows" {
            return;
        }
        write_atomic(dir.path(), Path::new(TRACES), &whole, Privacy::Private).unwrap();
        call_at(&records, dir.path(), now());
        // Where a file system gives no ids, this replacement cannot be told from the original.
        let told = file_id(&dir.path().join(TRACES)).unwrap().is_some();
        assert_eq!(records.store_opens(), if told { 2 } else { 1 });
    }

    #[test]
    fn a_call_for_another_data_folder_opens_that_folders_store() {
        let (dir, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let records = Records::start().unwrap();
        call_at(&records, dir.path(), now());
        call_at(&records, other.path(), now());
        assert_eq!(records.store_opens(), 2);
        assert_eq!(run_ids(&other.path().join(TRACES)).len(), 1);
    }

    /// Without file ids the file is told from a replacement by what it holds, so each of the
    /// checks is made here as a file system without ids would leave it.
    #[test]
    fn a_file_system_without_ids_tells_a_replacement_by_what_is_there() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(TRACES);
        let mut cache = CachedTraces::with_prune_every(at(3_600));
        cache
            .record_at(&path, RUN, now())
            .unwrap()
            .finish()
            .unwrap();
        let held = cache.cached.as_mut().unwrap();
        held.file_id = None;
        assert!(held.is_the_file_at(&path, None));
        let other = dir.path().join("other.db");
        write_atomic(dir.path(), Path::new("other.db"), b"x", Privacy::Private).unwrap();
        assert!(!held.is_the_file_at(&other, None));
        // Windows refuses to replace or remove a file SQLite holds open.
        if std::env::consts::FAMILY == "windows" {
            return;
        }
        write_atomic(dir.path(), Path::new(TRACES), b"", Privacy::Private).unwrap();
        assert!(!held.is_the_file_at(&path, None));
        remove(&path).unwrap();
        create_dir_private(&path).unwrap();
        assert!(!held.is_the_file_at(&path, None));
    }

    #[test]
    fn prune_failure_throttles_without_dropping_record_and_reopens_on_stale_clear() {
        let dir = tempfile::tempdir().unwrap();
        let traces_path = dir.path().join(TRACES);
        let t0 = now();
        let mut cache = CachedTraces::with_prune_every(at(3_600));
        cache
            .record_at(&traces_path, RUN, t0)
            .unwrap()
            .finish()
            .unwrap();
        assert_eq!((cache.opens, cache.prune_tries), (1, 1));

        // Contention, a refused write and a constraint say nothing of the file.
        for code in [
            ffi::SQLITE_BUSY,
            ffi::SQLITE_LOCKED,
            ffi::SQLITE_CONSTRAINT_TRIGGER,
            ffi::SQLITE_ABORT,
            ffi::SQLITE_READONLY,
        ] {
            assert!(!is_stale_store_error(&sqlite(code, None)), "{code}");
        }
        assert!(!is_stale_store_error(&sqlite(
            ffi::SQLITE_ERROR,
            Some("constraint failed")
        )));
        for code in [
            ffi::SQLITE_CANTOPEN,
            ffi::SQLITE_NOTADB,
            ffi::SQLITE_READONLY_DBMOVED,
        ] {
            assert!(is_stale_store_error(&sqlite(code, None)), "{code}");
        }
        let no_table = sqlite(ffi::SQLITE_ERROR, Some("no such table: runs"));
        assert!(is_stale_store_error(&no_table));
        assert!(is_stale_store_error(&Error::Io(std::io::Error::other(
            "gone"
        ))));

        // A prune that fails is not tried again until the next interval, and costs no record.
        cache.cached.as_mut().unwrap().next_prune = Instant::now();
        cache.finish_prune(Err(sqlite(ffi::SQLITE_READONLY, None)));
        assert!(cache.cached.as_ref().unwrap().next_prune > Instant::now() + at(1_800));
        assert_eq!(cache.prune_tries, 2);
        cache
            .record_at(&traces_path, RUN, t0)
            .unwrap()
            .finish()
            .unwrap();
        assert_eq!((cache.opens, cache.prune_tries), (1, 2));
        assert_eq!(run_ids(&traces_path).len(), 2);

        // One that finds the file moved closes the store, and the call reopens it.
        let mut zero = CachedTraces::with_prune_every(Duration::ZERO);
        zero.record_at(&traces_path, RUN, t0)
            .unwrap()
            .finish()
            .unwrap();
        zero.record_at(&traces_path, RUN, t0)
            .unwrap()
            .finish()
            .unwrap();
        assert_eq!((zero.opens, zero.prune_tries), (1, 2));
        zero.finish_prune(Err(sqlite(ffi::SQLITE_READONLY_DBMOVED, None)));
        assert!(zero.cached.is_none());
        assert_eq!(zero.prune_tries, 3);
        zero.record_at(&traces_path, RUN, t0)
            .unwrap()
            .finish()
            .unwrap();
        assert_eq!((zero.opens, zero.prune_tries), (2, 4));
        assert_eq!(run_ids(&traces_path).len(), 5);
    }

    fn percentile(sorted: &[Duration], pct: usize) -> Duration {
        sorted[(sorted.len() * pct).div_ceil(100) - 1]
    }

    /// The sorted time of each of 150 runs of `one`.
    fn sample(mut one: impl FnMut()) -> Vec<Duration> {
        let mut took: Vec<Duration> = (0..150)
            .map(|_| {
                let start = Instant::now();
                one();
                start.elapsed()
            })
            .collect();
        took.sort();
        took
    }

    /// Records through the held store and through a store opened for each call, back to back in
    /// one process so both see the same host.
    #[test]
    #[ignore = "MCP Records 150-call cached-Store ratio benchmark; run with BRAIN_PERF_QUIET=1 in --release"]
    fn records_cached_store_150_calls_ratio_against_uncached_open() {
        if cfg!(debug_assertions) {
            panic!("run with --release");
        }
        assert_eq!(std::env::var("BRAIN_PERF_QUIET").as_deref(), Ok("1"));
        let dir = tempfile::tempdir().unwrap();
        let records = Records::start().unwrap();
        let record = || {
            records.record(
                dir.path(),
                "claude-code",
                "room_list",
                json!({}),
                "ok",
                false,
            )
        };
        for _ in 0..5 {
            record();
        }
        let cached = sample(record);
        records.flush();
        let uncached = sample(|| {
            let mut run = brain_reflex::record(dir.path(), RUN);
            let request = json!({});
            let call = Call::new(Kind::Tool, "room_list", &request);
            let _ = run.call(call, || Ok(Reply::new(json!({}))));
            run.finish().unwrap();
        });
        let ms = |d: Duration| d.as_secs_f64() * 1_000.0;
        let (c50, c95) = (percentile(&cached, 50), percentile(&cached, 95));
        let (u50, u95) = (percentile(&uncached, 50), percentile(&uncached, 95));
        println!(
            "cached p50 {:.3} ms p95 {:.3} ms; uncached p50 {:.3} ms p95 {:.3} ms; drop p50 {:.3} ms p95 {:.3} ms",
            ms(c50),
            ms(c95),
            ms(u50),
            ms(u95),
            ms(u50) - ms(c50),
            ms(u95) - ms(c95),
        );
        assert!(c50 * 2 < u50, "{c50:?} against {u50:?}");
        assert!(c95 * 2 < u95, "{c95:?} against {u95:?}");
    }
}
