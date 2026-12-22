//! The screen capture job: a sample every ten seconds on its own thread, so a slow or stuck
//! probe never holds up the daemon's loop. It captures only while `brain-tray` holds its lock,
//! and each sample's probe calls are bounded by a timeout. The probe lives on one thread of its
//! own for as long as it answers, so a system that sets up a client per thread does so once. A
//! read past the timeout is dropped, and the samples after it are skipped until it comes back.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};

use brain_hours::{Directory, Hours};
use brain_index::files;
use brain_platform::clock::Clock;
use brain_platform::dirs::Dirs;
use brain_platform::fs::Lock;
use brain_platform::screen::{self, Probe};
use brain_screen::{
    Before, Capturer, Gated, KEEP_SECS, Keys, SAMPLE_SECS, Store, SystemKeys, before_probe,
};

use crate::out::terminal;
use crate::status_screen::WAITING;

/// The longest a sample's probe calls may take.
const TIMEOUT: Duration = Duration::from_secs(5);
/// How often the job removes segments past their keep.
const EXPIRE_EVERY: Duration = Duration::from_secs(24 * 3600);

type Read = Result<brain_screen::Window, Gated>;

/// Starts the job once a process: the daemon's loop may start over on another vault.
pub(super) fn start(dirs: &Dirs, clock: Arc<dyn Clock>) {
    static STARTED: Once = Once::new();
    let dirs = dirs.clone();
    STARTED.call_once(move || {
        let spawned = std::thread::Builder::new()
            .name("screen".into())
            .spawn(move || {
                let directory = || Hours::open(&dirs.data).and_then(|h| h.directory());
                let job = Job {
                    dirs: &dirs,
                    keys: Box::new(SystemKeys(&dirs)),
                    open_probe: Box::new(screen::open),
                    directory: Box::new(directory),
                    note: Box::new(note),
                    timeout: TIMEOUT,
                    capturer: None,
                    reader: None,
                    pending: false,
                    expired: None,
                };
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
    open_probe: Box<dyn FnMut() -> Result<Box<dyn Probe>, String> + 'a>,
    directory: Box<dyn Fn() -> anyhow::Result<Directory> + 'a>,
    /// Where a fault that does not stop capture is said.
    note: Box<dyn FnMut(String) + 'a>,
    timeout: Duration,
    capturer: Option<Capturer>,
    reader: Option<Reader>,
    /// Whether a read went past its timeout and has not come back.
    pending: bool,
    expired: Option<Instant>,
}

impl Job<'_> {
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
            store.set_setting(WAITING, "").map_err(text)?;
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
        if let Err(gate) = before_probe(&before.ctx, &before.rules) {
            return capturer.write(seen, Err(gate), now).map_err(text);
        }
        // A read that comes back late is stale; a probe that died with it is opened afresh below.
        if self.pending {
            let answer = self.reader.as_ref().map(|r| &r.answer);
            match answer.map(|a| a.recv_timeout(self.timeout)) {
                Some(Ok(_)) => {}
                Some(Err(RecvTimeoutError::Timeout)) => {
                    return Err("the screen probe has not answered; samples wait for it".into());
                }
                _ => self.reader = None,
            }
            self.pending = false;
            capturer.store().set_setting(WAITING, "").map_err(text)?;
        }
        if self.reader.is_none() {
            match (self.open_probe)() {
                Ok(probe) => self.reader = Some(reader(probe)),
                Err(why) => {
                    let closed = capturer.write(seen, Err(Gated::Unreadable), now);
                    closed.map_err(text)?;
                    return Err(why);
                }
            }
        }
        let Some(reader) = self.reader.as_ref() else {
            return Ok(());
        };
        let answer = match reader.ask.send(before) {
            Ok(()) => reader.answer.recv_timeout(self.timeout),
            Err(_) => Err(RecvTimeoutError::Disconnected),
        };
        match answer {
            Ok(read) => capturer.write(seen, read, now).map_err(text),
            Err(RecvTimeoutError::Timeout) => {
                self.pending = true;
                let store = capturer.store();
                store.set_setting(WAITING, &now.to_string()).map_err(text)?;
                Err(format!(
                    "a sample took longer than {} ms and was dropped",
                    self.timeout.as_millis()
                ))
            }
            Err(RecvTimeoutError::Disconnected) => {
                self.reader = None;
                Err("the screen probe failed".into())
            }
        }
    }
}

/// The thread the probe lives on: it reads the window in front for each sample it is asked.
struct Reader {
    ask: Sender<Before>,
    answer: Receiver<Read>,
}

fn text(e: rusqlite::Error) -> String {
    e.to_string()
}

fn reader(mut probe: Box<dyn Probe>) -> Reader {
    let (ask, asked) = mpsc::channel::<Before>();
    let (answered, answer) = mpsc::channel();
    std::thread::spawn(move || {
        for before in asked {
            let read = brain_screen::read(&mut *probe, &before.ctx, &before.rules);
            let _ = answered.send(read);
        }
    });
    Reader { ask, answer }
}

#[cfg(test)]
#[path = "screen_tests.rs"]
mod tests;
