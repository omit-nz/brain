//! The screen capture job: a sample every ten seconds on its own thread, so a slow or stuck
//! probe never holds up the daemon's loop. It captures only while `brain-tray` holds its lock,
//! and each sample's probe calls are bounded by a timeout. A read past it is dropped, and the
//! samples after it are skipped until that read comes back: a blocked probe keeps one thread.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};

use brain_hours::{Directory, Hours};
use brain_index::files;
use brain_platform::clock::Clock;
use brain_platform::dirs::Dirs;
use brain_platform::fs::Lock;
use brain_platform::screen::{self, Probe};
use brain_screen::{Before, Capturer, Gated, KEEP_SECS, Keys, SAMPLE_SECS, Store, SystemKeys};

use crate::out::terminal;

/// The longest a sample's probe calls may take.
const TIMEOUT: Duration = Duration::from_secs(5);
/// How often the job removes segments past their keep.
const EXPIRE_EVERY: Duration = Duration::from_secs(24 * 3600);

type ProbeFn<'a> = Box<dyn FnMut() -> Result<Box<dyn Probe>, String> + 'a>;
type DirectoryFn<'a> = Box<dyn Fn() -> anyhow::Result<Directory> + 'a>;
type NoteFn<'a> = Box<dyn FnMut(String) + 'a>;
type Read = Result<brain_screen::Window, Gated>;
type Answer = Receiver<(Box<dyn Probe>, Read)>;

/// Starts the job once a process: the daemon's loop may start over on another vault.
pub(super) fn start(dirs: &Dirs, clock: Arc<dyn Clock>) {
    static STARTED: Once = Once::new();
    let dirs = dirs.clone();
    STARTED.call_once(move || {
        let spawned = std::thread::Builder::new()
            .name("screen".into())
            .spawn(move || {
                let directory = || Hours::open(&dirs.data).and_then(|h| h.directory());
                let job = Job::new(
                    &dirs,
                    Box::new(SystemKeys(&dirs)),
                    Box::new(screen::open),
                    Box::new(directory),
                );
                run(job, &*clock)
            });
        if let Err(e) = spawned {
            note(format!("screen capture did not start: {e}"));
        }
    });
}

fn note(said: String) {
    eprintln!("{}", terminal(&said));
}

fn run(mut job: Job, clock: &dyn Clock) {
    let mut said = None;
    loop {
        let off = job.sample(clock.now().as_second()).err();
        if off != said {
            if let Some(why) = &off {
                note(format!("screen capture: {why}"));
            }
            said = off;
        }
        std::thread::sleep(Duration::from_secs(SAMPLE_SECS as u64));
    }
}

pub(super) struct Job<'a> {
    dirs: &'a Dirs,
    keys: Box<dyn Keys + 'a>,
    open_probe: ProbeFn<'a>,
    directory: DirectoryFn<'a>,
    /// Where a fault that does not stop capture is said.
    note: NoteFn<'a>,
    timeout: Duration,
    capturer: Option<Capturer>,
    probe: Option<Box<dyn Probe>>,
    /// A read that went past its timeout and has not come back.
    pending: Option<Answer>,
    expired: Option<Instant>,
}

impl<'a> Job<'a> {
    pub(super) fn new(
        dirs: &'a Dirs,
        keys: Box<dyn Keys + 'a>,
        open_probe: ProbeFn<'a>,
        directory: DirectoryFn<'a>,
    ) -> Job<'a> {
        Job {
            dirs,
            keys,
            open_probe,
            directory,
            note: Box::new(note),
            timeout: TIMEOUT,
            capturer: None,
            probe: None,
            pending: None,
            expired: None,
        }
    }

    /// One sample at `now`. An error is why capture is off this sample, said once by the loop.
    pub(super) fn sample(&mut self, now: i64) -> Result<(), String> {
        // Until the person's yes there is no record, and nothing to do.
        if !Store::exists(self.dirs) {
            self.capturer = None;
            return Ok(());
        }
        if self.capturer.is_none() {
            let store = Store::open(self.dirs, &*self.keys)
                .map_err(|e| format!("the screen record's key cannot be read: {e:#}"))?;
            // A segment a stopped daemon left open ends where it began, and no wait outlives it.
            store.close_left_open().map_err(text)?;
            store.set_waiting(None).map_err(text)?;
            self.capturer = Some(Capturer::new(store));
        }
        let Some(capturer) = self.capturer.as_mut() else {
            return Ok(());
        };
        // Expiry is tried once a day: a fault is said and capture goes on.
        if self.expired.is_none_or(|t| t.elapsed() >= EXPIRE_EVERY) {
            // The delete may have held even so: the error says only that expiry did not finish.
            if let Err(e) = capturer.store().expire(now - KEEP_SECS) {
                (self.note)(format!("screen capture: expiry did not finish: {e}"));
            }
            self.expired = Some(Instant::now());
        }
        let tray = Lock::is_held(&self.dirs.data.join(files::TRAY_LOCK));
        let before = capturer.before(now, tray, &(self.directory)());
        let before = before.map_err(text)?;
        let seen = before.seen;
        if let Some(gate) = before.gate() {
            return capturer.write(seen, Err(gate), now).map_err(text);
        }
        if let Some(answer) = self.pending.take() {
            match answer.recv_timeout(self.timeout) {
                // Its read is stale; the probe answers again below.
                Ok((probe, _)) => self.probe = Some(probe),
                Err(RecvTimeoutError::Timeout) => {
                    self.pending = Some(answer);
                    return Err("the screen probe has not answered; samples wait for it".into());
                }
                // It died with its read: a probe is opened afresh below.
                Err(RecvTimeoutError::Disconnected) => {}
            }
            capturer.store().set_waiting(None).map_err(text)?;
        }
        let probe = match self.probe.take() {
            Some(probe) => probe,
            None => match (self.open_probe)() {
                Ok(probe) => probe,
                Err(why) => {
                    let closed = capturer.write(seen, Err(Gated::Unreadable), now);
                    closed.map_err(text)?;
                    return Err(why);
                }
            },
        };
        let answer = read_on_its_own(probe, before);
        match answer.recv_timeout(self.timeout) {
            Ok((probe, read)) => {
                self.probe = Some(probe);
                capturer.write(seen, read, now).map_err(text)
            }
            Err(RecvTimeoutError::Timeout) => {
                self.pending = Some(answer);
                capturer.store().set_waiting(Some(now)).map_err(text)?;
                Err(format!(
                    "a sample took longer than {} ms and was dropped",
                    self.timeout.as_millis()
                ))
            }
            Err(RecvTimeoutError::Disconnected) => Err("the screen probe failed".into()),
        }
    }
}

fn text(e: rusqlite::Error) -> String {
    e.to_string()
}

/// Reads the window in front on a thread of its own, which sends the probe back with the read.
fn read_on_its_own(probe: Box<dyn Probe>, before: Before) -> Answer {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut probe = probe;
        let read = brain_screen::read(&mut *probe, &before.ctx, &before.rules);
        let _ = tx.send((probe, read));
    });
    rx
}

#[cfg(test)]
#[path = "screen_tests.rs"]
mod tests;
