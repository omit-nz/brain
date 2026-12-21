//! The screen capture job: a sample every ten seconds on its own thread, so a slow or stuck
//! probe never holds up the daemon's loop. It captures only while `brain-tray` holds its lock,
//! and each sample's probe calls are bounded by a timeout, past which the sample is dropped and
//! the probe opened afresh for the next.

use std::sync::mpsc;
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};

use brain_hours::{Directory, Hours};
use brain_index::files;
use brain_platform::clock::Clock;
use brain_platform::dirs::Dirs;
use brain_platform::fs::Lock;
use brain_platform::screen::{self, Probe};
use brain_screen::{Before, Capturer, Gated, Keys, SAMPLE_SECS, Store, SystemKeys};

use crate::out::terminal;

/// The longest a sample's probe calls may take.
const TIMEOUT: Duration = Duration::from_secs(5);
/// How often the job removes segments past their keep.
const EXPIRE_EVERY: Duration = Duration::from_secs(24 * 3600);

type ProbeFn<'a> = Box<dyn FnMut() -> Result<Box<dyn Probe>, String> + 'a>;
type DirectoryFn<'a> = Box<dyn Fn() -> anyhow::Result<Directory> + 'a>;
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
                let job = Job::new(
                    &dirs,
                    Box::new(SystemKeys(&dirs)),
                    Box::new(screen::open),
                    Box::new(directory),
                );
                run(job, &*clock)
            });
        if let Err(e) = spawned {
            eprintln!(
                "{}",
                terminal(&format!("screen capture did not start: {e}"))
            );
        }
    });
}

fn run(mut job: Job, clock: &dyn Clock) {
    let mut said = None;
    loop {
        let off = job.sample(clock.now().as_second()).err();
        if off != said {
            if let Some(why) = &off {
                eprintln!("{}", terminal(&format!("screen capture: {why}")));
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
    timeout: Duration,
    capturer: Option<Capturer>,
    probe: Option<Box<dyn Probe>>,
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
            timeout: TIMEOUT,
            capturer: None,
            probe: None,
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
            let store = Store::open(self.dirs, &Held(&*self.keys))
                .map_err(|e| format!("the screen record's key cannot be read: {e:#}"))?;
            self.capturer = Some(Capturer::new(store));
        }
        let Some(capturer) = self.capturer.as_mut() else {
            return Ok(());
        };
        if self.expired.is_none_or(|t| t.elapsed() >= EXPIRE_EVERY) {
            capturer.expire(now).map_err(|e| e.to_string())?;
            self.expired = Some(Instant::now());
        }
        let tray = Lock::is_held(&self.dirs.data.join(files::TRAY_LOCK));
        let before = capturer
            .before(now, tray, &(self.directory)())
            .map_err(|e| e.to_string())?;
        let seen = before.seen;
        if let Some(gate) = before.gate() {
            return capturer
                .write(seen, Err(gate), now)
                .map_err(|e| e.to_string());
        }
        let probe = match self.probe.take() {
            Some(probe) => probe,
            None => match (self.open_probe)() {
                Ok(probe) => probe,
                Err(why) => {
                    let closed = capturer.write(seen, Err(Gated::Unreadable), now);
                    closed.map_err(|e| e.to_string())?;
                    return Err(why);
                }
            },
        };
        let (probe, read) = read_within(probe, before, self.timeout)?;
        self.probe = Some(probe);
        capturer.write(seen, read, now).map_err(|e| e.to_string())
    }
}

/// The job's keys, which are chosen when it is made.
struct Held<'k>(&'k dyn Keys);

impl Keys for Held<'_> {
    fn load(&self) -> std::io::Result<Option<zeroize::Zeroizing<Vec<u8>>>> {
        self.0.load()
    }
}

/// Reads the window in front on a thread of its own. A probe that does not answer within
/// `timeout` stays with its thread, and the next sample opens another.
fn read_within(
    probe: Box<dyn Probe>,
    before: Before,
    timeout: Duration,
) -> Result<(Box<dyn Probe>, Read), String> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut probe = probe;
        let read = brain_screen::read(&mut *probe, &before.ctx, &before.rules);
        let _ = tx.send((probe, read));
    });
    rx.recv_timeout(timeout).map_err(|e| match e {
        mpsc::RecvTimeoutError::Timeout => format!(
            "a sample took longer than {} ms and was dropped",
            timeout.as_millis()
        ),
        mpsc::RecvTimeoutError::Disconnected => "the screen probe failed".into(),
    })
}

#[cfg(test)]
#[path = "screen_tests.rs"]
mod tests;
