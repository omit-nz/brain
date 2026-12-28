//! The run of the reader, inside the daemon, which is the one process that runs it. A pass takes
//! the first of these that holds:
//!
//! 1. Not installed, or not linked and nothing asked: run nothing.
//! 2. No reader runs and the wait is over: start it and say what was last stored.
//! 3. Events came: store them, ack, and end a pair request once connected.
//! 4. Unlink asked: tell the reader, wait for it to go, and forget the account.
//! 5. The reader ended, or a pass failed: drop it and wait, twice as long each time.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command as Process, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use brain_platform::fs::{append_to, create_dir_private, ensure_private_file};
use brain_whatsapp_wire::line::{MAX_LINE, decode, encode};
use brain_whatsapp_wire::proto::{Command, Envelope};

use crate::store::{Request, Store};

/// How long an idle pass waits, and a running one listens.
const POLL: Duration = Duration::from_millis(500);
const BACKOFF_START: Duration = Duration::from_secs(2);
const BACKOFF_CAP: Duration = Duration::from_secs(300);
/// The most events one transaction stores, and how long a batch waits to fill.
const BATCH: usize = 256;
const BATCH_WAIT: Duration = Duration::from_millis(50);
/// How long a reader has to leave once its stdin closes, and after `unlink`.
const EXIT_WAIT: Duration = Duration::from_secs(3);
const UNLINK_WAIT: Duration = Duration::from_secs(30);
/// A log past this is started afresh when the reader next starts.
const LOG_MAX: u64 = 1 << 20;

/// A running reader. Dropping it stops it.
pub trait Reader {
    fn tell(&mut self, command: &Command);
    /// The events that came within `wait` of the first, and whether the reader has ended.
    fn hear(&mut self, wait: Duration) -> (Vec<Envelope>, bool);
    /// Waits for a reader told to unlink to go.
    fn leave(&mut self);
}

pub trait Start {
    fn there(&self) -> bool;
    fn start(&mut self) -> io::Result<Box<dyn Reader>>;
}

pub struct Run<S> {
    store: Store,
    start: S,
    reader: Option<(Box<dyn Reader>, Instant)>,
    backoff: Duration,
    retry_at: Option<Instant>,
}

impl<S: Start> Run<S> {
    pub fn new(store: Store, start: S) -> Run<S> {
        Run {
            store,
            start,
            reader: None,
            backoff: BACKOFF_START,
            retry_at: None,
        }
    }

    pub fn store(&mut self) -> &mut Store {
        &mut self.store
    }

    /// One pass at `now`; returns how long to wait before the next. A failure drops the reader,
    /// which sends again what was not acked.
    pub fn pass(&mut self, now: Instant) -> anyhow::Result<Duration> {
        let done = self.step(now);
        if done.is_err() {
            self.ended(now);
        }
        done
    }

    fn step(&mut self, now: Instant) -> anyhow::Result<Duration> {
        let link = self.store.link()?;
        if !self.start.there() || !link.paired() && link.request.is_none() {
            self.reader = None;
            return Ok(POLL);
        }
        if self.reader.is_none() {
            if self.retry_at.is_some_and(|at| now < at) {
                return Ok(POLL);
            }
            match self.start.start() {
                Ok(reader) => self.reader = Some((reader, now)),
                Err(e) => {
                    self.ended(now);
                    return Err(e.into());
                }
            }
            if let Some((reader, _)) = &mut self.reader {
                reader.tell(&Command::Hello { acked: link.cursor });
            }
        }
        let Some((reader, _)) = &mut self.reader else {
            return Ok(POLL);
        };
        let (batch, ended) = reader.hear(POLL);
        if !batch.is_empty() {
            let seq = self.store.apply(&batch)?;
            reader.tell(&Command::Ack { seq });
        }
        let link = self.store.link()?;
        match link.request {
            Some(Request::Unlink) => {
                reader.tell(&Command::Unlink);
                reader.leave();
                self.reader = None;
                self.store.forget_account()?;
                return Ok(Duration::ZERO);
            }
            Some(Request::Pair) if matches!(link.state.as_str(), "connected" | "syncing") => {
                self.store.ask(None)?;
            }
            _ => {}
        }
        if ended {
            self.ended(now);
            return Ok(POLL);
        }
        Ok(Duration::ZERO)
    }

    /// Drops the reader. The wait doubles to its cap, and starts over after a run longer than
    /// the cap.
    fn ended(&mut self, now: Instant) {
        let started = self.reader.take().map_or(now, |(_, started)| started);
        if now.saturating_duration_since(started) > BACKOFF_CAP {
            self.backoff = BACKOFF_START;
        }
        self.retry_at = Some(now + self.backoff);
        self.backoff = (self.backoff * 2).min(BACKOFF_CAP);
    }
}

/// The reader as a program: `program --data-dir <dir>`, its log beside its session.
pub struct Program {
    pub program: PathBuf,
    pub dir: PathBuf,
}

impl Start for Program {
    fn there(&self) -> bool {
        self.program.is_file()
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
}

impl Running {
    fn wait(&mut self, within: Duration) -> bool {
        let until = Instant::now() + within;
        while Instant::now() < until {
            if self.child.try_wait().ok().flatten().is_some() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }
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

    fn leave(&mut self) {
        self.wait(UNLINK_WAIT);
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stdin = None;
        if !self.wait(EXIT_WAIT) {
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

/// The thread that runs the passes. Dropping it stops the reader.
pub struct Supervisor {
    stop: Option<mpsc::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Supervisor {
    /// Runs `program` for the data folder `data`. Nothing is made there until the store is, so
    /// a person who never links has no file of it.
    pub fn spawn(data: PathBuf, program: PathBuf) -> io::Result<Supervisor> {
        let (stop, stopped) = mpsc::channel::<()>();
        let thread = std::thread::Builder::new()
            .name("brain-chats".into())
            .spawn(move || {
                let waits =
                    |wait| matches!(stopped.recv_timeout(wait), Err(RecvTimeoutError::Timeout));
                let store = loop {
                    if data.join(crate::FILE).exists()
                        && let Ok(store) = Store::open(&data)
                    {
                        break store;
                    }
                    if !waits(POLL) {
                        return;
                    }
                };
                let dir = data.join("whatsapp");
                let mut run = Run::new(store, Program { program, dir });
                let mut said = false;
                loop {
                    let wait = run.pass(Instant::now()).unwrap_or_else(|e| {
                        if !said {
                            eprintln!(
                                "brain: the chat reader stopped and will be tried again: {e:#}"
                            );
                            said = true;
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
            thread: Some(thread),
        })
    }
}

impl Drop for Supervisor {
    fn drop(&mut self) {
        self.stop = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use brain_whatsapp_wire::proto::Event;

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
    fn a_line_too_long_or_cut_off_ends_the_reading() {
        for bytes in [vec![b'a'; MAX_LINE + 2], line(1)[..5].to_vec()] {
            let (tx, rx) = mpsc::channel();
            read_lines(bytes.as_slice(), &tx);
            assert!(rx.try_recv().is_err());
        }
    }
}
