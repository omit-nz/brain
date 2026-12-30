//! The run of the reader, inside the daemon, which is the one process that runs it. A pass takes
//! the first of these that holds:
//!
//! 1. Not linked, and no reader runs or nothing is asked: once no reader holds the spool, store
//!    what it holds and remove it. With nothing asked, or the spool held, run nothing. Not
//!    installed or banned: run nothing.
//! 2. No reader runs and the wait is over, or something new was just asked: start it and say what
//!    was last stored, which is nothing when there is no spool. After WhatsApp turned one away,
//!    only a new ask or an unlink starts one.
//! 3. Events came: store them, ack, and end a pair request once connected.
//! 4. Unlink asked: tell the reader. Once it has gone well, store what its spool still holds,
//!    remove it and forget the account.
//! 5. The reader ended, or a pass failed: drop it and wait to start one, twice as long each time.
//!    A spool with no account that could not be stored is tried again at the next pass.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command as Process, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use brain_platform::fs::{
    Lock, append_to, create_dir_private, ensure_private_file, remove_leftovers,
};
use brain_whatsapp_wire::line::{MAX_LINE, decode, encode};
use brain_whatsapp_wire::proto::{
    self, Command, ConnState, DISCONNECT_WAIT, Envelope, Event, LEAVE_WAIT,
};
use brain_whatsapp_wire::spool::{FILE as SPOOL, LOCK, Spool};

use crate::store::{Request, Store};

/// How long an idle pass waits, and a running one listens.
const POLL: Duration = Duration::from_millis(500);
const BACKOFF_START: Duration = Duration::from_secs(2);
const BACKOFF_CAP: Duration = Duration::from_secs(300);
/// The most events one transaction stores, and how long a batch waits to fill.
const BATCH: usize = 256;
const BATCH_WAIT: Duration = Duration::from_millis(50);
/// Spare time on top of what the reader says it takes.
const SPARE: Duration = Duration::from_secs(5);
/// How long a reader has to leave once its stdin closes: killed sooner, it may leave a session
/// that WhatsApp ended on disk.
const EXIT_WAIT: Duration = DISCONNECT_WAIT
    .saturating_add(LEAVE_WAIT)
    .saturating_add(SPARE);
/// How long a reader has after `unlink`, which it answers and then leaves.
const UNLINK_WAIT: Duration = proto::UNLINK_WAIT.saturating_add(EXIT_WAIT);
/// How often an idle run tries again to scrub.
const SCRUB_EVERY: Duration = Duration::from_secs(30);
const SCRUB_CAP: Duration = Duration::from_secs(3600);
/// A log past this is started afresh when the reader next starts.
const LOG_MAX: u64 = 1 << 20;

/// A running reader. Dropping it stops it.
pub trait Reader {
    fn tell(&mut self, command: &Command);
    /// The events that came within `wait` of the first, and whether the reader has ended.
    fn hear(&mut self, wait: Duration) -> (Vec<Envelope>, bool);
    /// Waits for a reader told to unlink to go: true only when it left having done it, and it
    /// has gone.
    fn leave(&mut self) -> bool;
}

pub trait Start {
    fn there(&self) -> bool;
    fn start(&mut self) -> io::Result<Box<dyn Reader>>;
    /// Whether there is a spool. Without one the next reader numbers from 1.
    fn has_spool(&self) -> io::Result<bool>;
    /// What a reader that has gone still holds to send above `acked`.
    fn unsent(&mut self, acked: u64) -> io::Result<Unsent>;
    /// Removes what an unlinked reader still holds to send, so the next account is not sent it.
    fn forget_unsent(&mut self) -> io::Result<()>;
}

pub enum Unsent {
    /// A reader still runs, and may be writing it.
    Held,
    /// There is no spool.
    Nothing,
    /// What the spool holds, with the lock that keeps a reader off it until it is removed.
    Spool(Vec<Envelope>, Option<Lock>),
}

pub struct Run<S> {
    store: Store,
    start: S,
    reader: Option<(Box<dyn Reader>, Instant)>,
    backoff: Duration,
    retry_at: Option<Instant>,
    /// What the person asked at the last pass: a new ask does not wait, a retry of it does.
    asked: Option<Request>,
    /// A failure has been said, and no batch has been stored since.
    said: bool,
    /// A reader of this run said WhatsApp turned it away, and nothing new has been asked since.
    refused: bool,
    scrub_at: Option<Instant>,
    /// How long after a scrub that did not finish the next one is tried.
    scrub_wait: Duration,
}

impl<S: Start> Run<S> {
    pub fn new(store: Store, start: S) -> Run<S> {
        Run {
            store,
            start,
            reader: None,
            backoff: BACKOFF_START,
            retry_at: None,
            asked: None,
            said: false,
            refused: false,
            scrub_at: None,
            scrub_wait: SCRUB_EVERY,
        }
    }

    pub fn store(&mut self) -> &mut Store {
        &mut self.store
    }

    /// Whether the failure the last pass returned is news.
    pub fn worth_saying(&mut self) -> bool {
        !std::mem::replace(&mut self.said, true)
    }

    /// One pass; returns how long to wait before the next. A failure drops the reader, which
    /// sends again what was not acked. `clock` is asked again after anything that can take long.
    pub fn pass(&mut self, clock: &dyn Fn() -> Instant) -> anyhow::Result<Duration> {
        let done = self.step(clock);
        if done.is_err() {
            self.ended(clock);
        }
        done
    }

    fn step(&mut self, clock: &dyn Fn() -> Instant) -> anyhow::Result<Duration> {
        // Each batch scrubs too: this is for what a reader in the way or a full disk left.
        if self.scrub_at.is_none_or(|at| clock() >= at) {
            // A full disk would have the whole database rewritten each time, so ever later.
            let (next, after) = if self.store.scrub() {
                (SCRUB_EVERY, SCRUB_EVERY)
            } else {
                (self.scrub_wait, (self.scrub_wait * 2).min(SCRUB_CAP))
            };
            self.scrub_at = Some(clock() + next);
            self.scrub_wait = after;
        }
        let now = clock();
        let mut link = self.store.link()?;
        // Heard before the drain, which can fail or find the spool held.
        if link.request.is_none() {
            self.asked = None;
        }
        let drains = !link.paired() && (link.request.is_none() || self.reader.is_none());
        if drains {
            // It has gone before its spool is read. A phone that ends the session leaves the
            // last lines there, with words that may since have been deleted.
            self.reader = None;
            if !self.drain(link.cursor)? {
                // What is asked stays new for the pass that gets the spool.
                return Ok(POLL);
            }
            link = self.store.link()?;
        }
        // After the drain, so a new ask also clears a refusal that only the spool heard.
        if link.request.is_some() && link.request != self.asked {
            self.retry_at = None;
            self.backoff = BACKOFF_START;
            self.refused = false;
        }
        self.asked = link.request;
        if drains && link.request.is_none() {
            return Ok(POLL);
        }
        if !self.start.there() {
            self.reader = None;
            // Said once: a pair request stands, and waits for a reader.
            if link.state != "no-reader" {
                self.store.no_reader()?;
            }
            return Ok(POLL);
        }
        if self.store.banned(&link) {
            self.reader = None;
            return Ok(POLL);
        }
        if self.reader.is_none() {
            // Turned away for good: only a new ask, or a new daemon, tries again. An unlink is
            // tried until it is done.
            if self.refused && link.request != Some(Request::Unlink) {
                return Ok(POLL);
            }
            if self.retry_at.is_some_and(|at| now < at) {
                return Ok(POLL);
            }
            // With no spool the reader numbers from 1, so the count goes back first, or its
            // first events would read as stored.
            let mut acked = link.cursor;
            if acked != 0 && !self.start.has_spool()? {
                self.store.rewind()?;
                acked = 0;
            }
            // `pass` counts a failed start.
            self.reader = Some((self.start.start()?, now));
            if let Some((reader, _)) = &mut self.reader {
                reader.tell(&Command::Hello { acked });
            }
        }
        let Some((reader, _)) = &mut self.reader else {
            return Ok(POLL);
        };
        let (batch, ended) = reader.hear(POLL);
        if let Some(last) = batch.last().map(|e| e.seq) {
            let seq = store(&mut self.store, &mut self.refused, &batch)?;
            reader.tell(&Command::Ack { seq });
            // A new reader is told what was stored and sends again from there.
            anyhow::ensure!(seq >= last, "the chat reader skipped from event {seq}");
            // Only once all of it is stored: a batch that fails at every try is said once.
            self.said = false;
        }
        let link = self.store.link()?;
        match link.request {
            // A reader that has ended is not there to be told: the next one is.
            Some(Request::Unlink) if !ended => {
                reader.tell(&Command::Unlink);
                if reader.leave() {
                    self.reader = None;
                    // Leaving with success does not say brain was sent every line, so the spool
                    // is read. Before the account goes: a failure leaves the unlink asked and the
                    // lines there, and a delete among them must be obeyed.
                    if self.drain(link.cursor)? {
                        self.store.forget_account()?;
                        return Ok(Duration::ZERO);
                    }
                }
                self.ended(clock);
                return Ok(POLL);
            }
            // Not before the account is known, or nothing would keep the reader running.
            Some(Request::Pair)
                if link.paired() && matches!(link.state.as_str(), "connected" | "syncing") =>
            {
                self.store.paired_as_asked()?;
            }
            _ => {}
        }
        if ended {
            self.ended(clock);
            return Ok(POLL);
        }
        Ok(Duration::ZERO)
    }

    /// Stores what a reader that has gone still holds above `acked`, then removes it. False
    /// while a reader still holds it.
    fn drain(&mut self, acked: u64) -> anyhow::Result<bool> {
        match self.start.unsent(acked)? {
            Unsent::Held => return Ok(false),
            Unsent::Nothing => {}
            Unsent::Spool(events, _lock) => {
                for batch in events.chunks(BATCH) {
                    let seq = store(&mut self.store, &mut self.refused, batch)?;
                    anyhow::ensure!(
                        batch.last().is_none_or(|e| e.seq <= seq),
                        "the chat reader skipped from event {seq}"
                    );
                }
                self.start.forget_unsent()?;
            }
        }
        Ok(true)
    }

    /// Drops the reader. The wait doubles to its cap, and starts over after a run longer than
    /// the cap.
    fn ended(&mut self, clock: &dyn Fn() -> Instant) {
        let started = self.reader.take().map(|(_, started)| started);
        // Asked only now: a reader that hangs is given its time to leave as it is dropped.
        let now = clock();
        let started = started.unwrap_or(now);
        if now.saturating_duration_since(started) > BACKOFF_CAP {
            self.backoff = BACKOFF_START;
        }
        self.retry_at = Some(now + self.backoff);
        self.backoff = (self.backoff * 2).min(BACKOFF_CAP);
    }
}

/// Stores a batch and returns the sequence number to ack. The last state stored says whether
/// WhatsApp turned the reader away: an old refusal is sent again ahead of what came after it.
fn store(store: &mut Store, refused: &mut bool, batch: &[Envelope]) -> anyhow::Result<u64> {
    let seq = store.apply(batch)?;
    let state = batch.iter().rev().find_map(|e| match &e.event {
        Event::State { state } if e.seq <= seq => Some(state),
        _ => None,
    });
    if let Some(state) = state {
        *refused = matches!(state, ConnState::Refused { .. });
    }
    Ok(seq)
}

/// The reader as a program: `program --data-dir <dir>`, its log beside its session.
pub struct Program {
    pub program: PathBuf,
    pub dir: PathBuf,
    /// Set when the daemon is ending, so no wait for an unlink holds it.
    pub stopping: Arc<AtomicBool>,
}

impl Start for Program {
    fn there(&self) -> bool {
        self.program.is_file()
    }

    fn has_spool(&self) -> io::Result<bool> {
        self.dir.join(SPOOL).try_exists()
    }

    fn unsent(&mut self, acked: u64) -> io::Result<Unsent> {
        // Looked for first: a person who never linked gets no folder and no lock file.
        if !self.has_spool()? {
            return Ok(Unsent::Nothing);
        }
        // A daemon that was ended by a signal leaves its reader running for a while.
        let Some(lock) = Lock::try_acquire(&self.dir.join(LOCK))? else {
            return Ok(Unsent::Held);
        };
        // With the lock no one else writes here: what a killed rewrite left holds words.
        remove_leftovers(&self.dir)?;
        let events = Spool::open(&self.dir.join(SPOOL))?.hello(acked)?;
        Ok(Unsent::Spool(events, Some(lock)))
    }

    fn forget_unsent(&mut self) -> io::Result<()> {
        brain_platform::fs::remove(&self.dir.join(SPOOL))
    }

    fn start(&mut self) -> io::Result<Box<dyn Reader>> {
        create_dir_private(&self.dir)?;
        let log = self.dir.join("reader.log");
        if std::fs::metadata(&log).is_ok_and(|m| m.len() > LOG_MAX) {
            brain_platform::fs::remove(&log)?;
        }
        ensure_private_file(&self.dir, Path::new("reader.log"))?;
        let mut child = Process::new(&self.program)
            .arg("--data-dir")
            .arg(&self.dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(append_to(&log)?)
            .spawn()?;
        let (stdin, stdout) = (child.stdin.take(), child.stdout.take());
        let (tx, lines) = mpsc::channel();
        // Made before anything else can fail, so every way out of here stops and reaps it.
        let running = Running {
            child,
            stdin,
            lines,
            stopping: self.stopping.clone(),
        };
        if let Some(stdout) = stdout {
            std::thread::Builder::new()
                .name("brain-chats-read".into())
                .spawn(move || read_lines(stdout, &tx))?;
        }
        Ok(Box::new(running))
    }
}

struct Running {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: mpsc::Receiver<Envelope>,
    stopping: Arc<AtomicBool>,
}

impl Running {
    /// How the reader left, if it did within `within` and before a stop.
    fn wait(&mut self, within: Duration, stop: Option<&AtomicBool>) -> Option<ExitStatus> {
        poll(within, stop, || self.child.try_wait().ok().flatten())
    }
}

/// Asks `done` until it answers, `within` passes or `stop` is set.
fn poll<T>(
    within: Duration,
    stop: Option<&AtomicBool>,
    mut done: impl FnMut() -> Option<T>,
) -> Option<T> {
    let until = Instant::now() + within;
    while Instant::now() < until {
        if let Some(done) = done() {
            return Some(done);
        }
        if stop.is_some_and(|s| s.load(Ordering::Relaxed)) {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    None
}

impl Reader for Running {
    fn tell(&mut self, command: &Command) {
        // A write to a reader that has gone fails, and its stdout's end says so next.
        if let Some(stdin) = &mut self.stdin {
            let _ = stdin
                .write_all(&encode(command))
                .and_then(|()| stdin.flush());
        }
    }

    fn hear(&mut self, wait: Duration) -> (Vec<Envelope>, bool) {
        gather(&self.lines, wait)
    }

    fn leave(&mut self) -> bool {
        let stopping = self.stopping.clone();
        self.wait(UNLINK_WAIT, Some(&stopping))
            .is_some_and(|left| left.success())
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stdin = None;
        if self.wait(EXIT_WAIT, None).is_none() {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
    }
}

fn gather(lines: &mpsc::Receiver<Envelope>, wait: Duration) -> (Vec<Envelope>, bool) {
    let mut batch = Vec::new();
    let mut wait = wait;
    let mut until = None;
    while batch.len() < BATCH {
        match lines.recv_timeout(wait) {
            Ok(e) => batch.push(e),
            Err(RecvTimeoutError::Disconnected) => return (batch, true),
            Err(RecvTimeoutError::Timeout) => break,
        }
        let until = *until.get_or_insert_with(|| Instant::now() + BATCH_WAIT);
        wait = until.saturating_duration_since(Instant::now());
    }
    (batch, false)
}

/// Reads the reader's lines until one does not read, is longer than `MAX_LINE`, or the pipe
/// ends. A line is never held whole past `MAX_LINE`.
fn read_lines(from: impl Read, tx: &mpsc::Sender<Envelope>) {
    let mut from = BufReader::new(from);
    loop {
        let mut line = Vec::new();
        let read = (&mut from)
            .take(MAX_LINE as u64 + 1)
            .read_until(b'\n', &mut line);
        if !matches!(read, Ok(n) if n > 0) || line.pop() != Some(b'\n') {
            return;
        }
        let Ok(e) = decode::<Envelope>(&line) else {
            return;
        };
        if tx.send(e).is_err() {
            return;
        }
    }
}

/// The store once it is there and opens, or nothing when `waits` says to stop. A database that
/// will not open is said once and tried ever less often.
fn opened(
    data: &Path,
    mut waits: impl FnMut(Duration) -> bool,
    mut say: impl FnMut(&str),
) -> Option<Store> {
    let mut wait = POLL;
    let mut said = false;
    loop {
        if data.join(crate::FILE).exists() {
            match Store::open(data) {
                Ok(store) => return Some(store),
                Err(e) => {
                    if !said {
                        say(&format!("{e:#}"));
                        said = true;
                    }
                    wait = (wait * 2).min(BACKOFF_CAP);
                }
            }
        }
        if !waits(wait) {
            return None;
        }
    }
}

/// The thread that runs the passes. Dropping it stops the reader.
pub struct Supervisor {
    stop: Option<mpsc::Sender<()>>,
    stopping: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Supervisor {
    /// Runs `program` for the data folder `data`. Nothing is made there until the store is, so
    /// a person who never links has no file of it.
    pub fn spawn(data: PathBuf, program: PathBuf) -> io::Result<Supervisor> {
        let (stop, stopped) = mpsc::channel::<()>();
        let stopping = Arc::new(AtomicBool::new(false));
        let ending = stopping.clone();
        let thread = std::thread::Builder::new()
            .name("brain-chats".into())
            .spawn(move || {
                let waits =
                    |wait| matches!(stopped.recv_timeout(wait), Err(RecvTimeoutError::Timeout));
                let say = |e: &str| eprintln!("brain: the chats could not be opened: {e}");
                let Some(store) = opened(&data, waits, say) else {
                    return;
                };
                let dir = data.join("whatsapp");
                let mut run = Run::new(
                    store,
                    Program {
                        program,
                        dir,
                        stopping: ending,
                    },
                );
                loop {
                    let wait = run.pass(&Instant::now).unwrap_or_else(|e| {
                        if run.worth_saying() {
                            eprintln!(
                                "brain: the chat reader stopped and will be tried again: {e:#}"
                            );
                        }
                        POLL
                    });
                    if !waits(wait) {
                        return;
                    }
                }
            })?;
        Ok(Supervisor {
            stop: Some(stop),
            stopping,
            thread: Some(thread),
        })
    }
}

impl Drop for Supervisor {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Relaxed);
        self.stop = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(seq: u64) -> Vec<u8> {
        encode(&Envelope {
            seq,
            event: Event::Lost { since: seq },
        })
    }

    #[test]
    fn lines_are_read_until_one_that_does_not_read() {
        let bytes = [line(1), b"not json\n".to_vec(), line(2)].concat();
        let (tx, rx) = mpsc::channel();
        read_lines(bytes.as_slice(), &tx);
        drop(tx);
        let (batch, ended) = gather(&rx, Duration::ZERO);
        assert!(ended);
        assert_eq!(batch.iter().map(|e| e.seq).collect::<Vec<_>>(), [1]);
    }

    #[test]
    fn a_database_that_will_not_open_is_said_once_and_tried_ever_less_often() {
        let dir = tempfile::tempdir().unwrap();
        create_dir_private(&dir.path().join(crate::FILE)).unwrap();
        let (mut waits, mut said) = (Vec::new(), 0);
        let store = opened(
            dir.path(),
            |wait| {
                waits.push(wait);
                waits.len() < 3
            },
            |_| said += 1,
        );
        assert!(store.is_none());
        assert_eq!(said, 1);
        assert_eq!(waits, [POLL * 2, POLL * 4, POLL * 8]);
    }

    #[test]
    fn a_stop_ends_the_wait_for_an_unlink() {
        let mut asked = 0;
        let left = poll(UNLINK_WAIT, Some(&AtomicBool::new(true)), || {
            asked += 1;
            None::<()>
        });
        assert_eq!((left, asked), (None, 1));
    }

    /// The reader takes up to 25 s to unlink, 10 to disconnect and 5 to leave, and the last two
    /// however it ends. Killed sooner, it leaves a dead session on disk.
    #[test]
    fn a_reader_is_given_the_time_it_says_it_needs() {
        assert!(UNLINK_WAIT >= Duration::from_secs(40), "{UNLINK_WAIT:?}");
        assert!(EXIT_WAIT >= Duration::from_secs(15), "{EXIT_WAIT:?}");
    }

    #[test]
    fn a_line_of_the_longest_length_is_read() {
        let pad = MAX_LINE - line(1).len() - r#","x":"""#.len() + 1;
        let mut bytes = line(1);
        bytes.truncate(bytes.len() - 2);
        bytes.extend(format!(r#","x":"{}"}}"#, "a".repeat(pad)).bytes());
        bytes.push(b'\n');
        assert_eq!(bytes.len(), MAX_LINE + 1);
        let (tx, rx) = mpsc::channel();
        read_lines(bytes.as_slice(), &tx);
        assert!(rx.try_recv().is_ok());
    }

    #[test]
    fn a_line_too_long_or_cut_off_ends_the_reading() {
        for bytes in [vec![b'a'; MAX_LINE + 2], line(1)[..5].to_vec()] {
            let (tx, rx) = mpsc::channel();
            read_lines(bytes.as_slice(), &tx);
            assert!(rx.try_recv().is_err());
        }
    }
}
