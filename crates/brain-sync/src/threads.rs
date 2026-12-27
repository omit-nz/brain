//! The two threads of team sync: one runs the passes, one reads the relay's socket. Neither is
//! the caller's, so a save never waits for the relay, and neither wakes on a timer unless a send
//! failed or the socket is down.

use std::collections::BTreeMap;
use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use brain_wire::{Prove, ServerMsg};

use crate::pass::{SyncPass, Unsent, Work};
use crate::transport::{Offline, Pushes, Transport};
use crate::waiter::{Timer, Waiter, Woken};

/// How long a changed file is left alone before a pass reads it: the hook that marks an agent's
/// write runs just after the save.
pub const SETTLE: Duration = Duration::from_secs(2);
/// How many times a save made while settling starts it again before the pass runs anyway.
const MOST_SETTLES: u32 = 5;
/// How long after a failed pass it is tried once more.
pub const RETRY: Duration = Duration::from_secs(60);
/// The first wait before the socket is opened again, doubled each time up to `MOST_BACKOFF`.
pub const BACKOFF: Duration = Duration::from_secs(1);
pub const MOST_BACKOFF: Duration = Duration::from_secs(5 * 60);

/// The most logs one pass is asked for by name. The relay names them, so past this the pass is a
/// full one, which reads every folder here.
const MOST_MOVED: usize = 1024;

impl Work {
    fn add(&mut self, more: Work) {
        self.full |= more.full;
        self.saved |= more.saved;
        self.team |= more.team;
        for (log, head) in more.moved {
            if self.moved.len() >= MOST_MOVED && !self.moved.contains_key(&log) {
                self.full = true;
                continue;
            }
            let held = self.moved.entry(log).or_insert(head);
            if head.seq > held.seq {
                *held = head;
            }
        }
    }
}

/// What the threads do, which the caller provides.
pub trait Passes: Send + Sync {
    /// `stop` turns true when the threads are told to end: a pass looks at it between requests and
    /// returns `Unsent`, so a stop does not wait out a first sync.
    fn run(&self, work: &Work, stop: &AtomicBool) -> Result<(), Unsent>;
}

impl<T: Transport + Send> Passes for SyncPass<T> {
    fn run(&self, work: &Work, stop: &AtomicBool) -> Result<(), Unsent> {
        SyncPass::run(self, work, stop)
    }
}

/// The relay's socket, as the threads open it.
pub trait Link: Send + Sync {
    fn connect(&self) -> Result<Arc<dyn Pushes>, Offline>;
    /// The answer to the socket's challenge.
    fn prove(&self, challenge: [u8; 32]) -> Prove;
    /// Whether the socket opened last stayed up long enough for the backoff to start over. A relay
    /// that takes each socket and drops it at once is not asked every second.
    fn steady(&self) -> bool;
}

/// What is waited on. `settle` and `backoff` are woken only to end.
#[derive(Clone)]
pub struct Waiters {
    /// Between passes.
    pub work: Arc<dyn Waiter>,
    /// While a saved file settles.
    pub settle: Arc<dyn Waiter>,
    /// Before the socket is opened again.
    pub backoff: Arc<dyn Waiter>,
    /// By `Threads::ended_within`, for the pass thread to end.
    pub done: Arc<dyn Waiter>,
}

impl Default for Waiters {
    fn default() -> Waiters {
        Waiters {
            work: Arc::new(Timer::default()),
            settle: Arc::new(Timer::default()),
            backoff: Arc::new(Timer::default()),
            done: Arc::new(Timer::default()),
        }
    }
}

/// What has been asked for and not yet taken.
#[derive(Default)]
struct Pending {
    work: Work,
    /// Counts saves, so settling can tell that one landed during it.
    saves: u64,
}

struct Shared {
    pending: Mutex<Pending>,
    stop: AtomicBool,
    /// The pass thread has run its last pass.
    ended: AtomicBool,
    waiters: Waiters,
    socket: Mutex<Option<Arc<dyn Pushes>>>,
}

/// A value here is whole after a panic elsewhere: each is replaced, never half written.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn ask(&self, work: Work) {
        let mut pending = lock(&self.pending);
        pending.saves += u64::from(work.saved);
        pending.work.add(work);
        drop(pending);
        self.waiters.work.wake();
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }
}

/// The running threads. Dropping it tells both to end and waits for neither.
pub struct Threads {
    shared: Arc<Shared>,
}

impl Threads {
    /// Starts both threads and asks for a full pass.
    pub fn start(
        passes: Arc<dyn Passes>,
        link: Arc<dyn Link>,
        waiters: Waiters,
    ) -> std::io::Result<Threads> {
        let shared = Arc::new(Shared {
            pending: Mutex::default(),
            stop: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            waiters,
            socket: Mutex::new(None),
        });
        let threads = Threads {
            shared: Arc::clone(&shared),
        };
        shared.ask(Work {
            full: true,
            ..Work::default()
        });
        let runs = Arc::clone(&shared);
        thread::Builder::new()
            .name("sync-pass".into())
            .spawn(move || {
                run(&runs, &*passes);
                runs.ended.store(true, Ordering::SeqCst);
                runs.waiters.done.wake();
            })?;
        thread::Builder::new()
            .name("sync-socket".into())
            .spawn(move || listen(&shared, &*link))?;
        Ok(threads)
    }

    /// A note was saved. It returns at once, whatever a pass is doing.
    pub fn saved(&self) {
        self.shared.ask(Work {
            saved: true,
            ..Work::default()
        });
    }

    /// Tells both threads to end: `off`, `leave`, a removal and a daemon stop. It waits for
    /// neither.
    pub fn end(&self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        if let Some(socket) = lock(&self.shared.socket).as_ref() {
            socket.close();
        }
        let waiters = &self.shared.waiters;
        waiters.work.wake();
        waiters.settle.wake();
        waiters.backoff.wake();
    }

    /// Whether no pass runs any more. The socket thread may still be in a connect, which nothing
    /// can cut short; it closes what that opens and ends.
    pub fn ended(&self) -> bool {
        self.shared.ended.load(Ordering::SeqCst)
    }

    /// `ended`, after waiting at most `at_most` for it.
    pub fn ended_within(&self, at_most: Duration) -> bool {
        if !self.ended() {
            // The pass thread wakes this after it sets `ended`, and a wake is kept, so none is
            // missed between the look and the wait.
            self.shared.waiters.done.wait(Some(at_most));
        }
        self.ended()
    }
}

impl Drop for Threads {
    fn drop(&mut self) {
        self.end();
    }
}

/// Takes what has been asked for, once the files saved for it have been left alone for `SETTLE`.
/// None when the threads are to end.
fn take(shared: &Shared) -> Option<Work> {
    let mut pending = lock(&shared.pending);
    let mut seen = None;
    for _ in 0..=MOST_SETTLES {
        let reads = pending.work.full || pending.work.saved;
        if !reads || seen == Some(pending.saves) {
            break;
        }
        seen = Some(pending.saves);
        drop(pending);
        shared.waiters.settle.wait(Some(SETTLE));
        if shared.stopped() {
            return None;
        }
        pending = lock(&shared.pending);
    }
    Some(std::mem::take(&mut pending.work))
}

fn run(shared: &Shared, passes: &dyn Passes) {
    // Work a pass failed at, kept for the next.
    let mut unsent = Work::default();
    let mut retry = None;
    loop {
        let woken = shared.waiters.work.wait(retry);
        if shared.stopped() {
            return;
        }
        // A wake with nothing to do was already served by the pass before.
        if woken == Woken::Signalled && lock(&shared.pending).work == Work::default() {
            continue;
        }
        let retrying = woken == Woken::TimedOut;
        let Some(asked) = take(shared) else {
            return;
        };
        let mut work = std::mem::take(&mut unsent);
        work.add(asked);
        // A pass that panics is one that failed: the thread stays for the next.
        let ran = panic::catch_unwind(AssertUnwindSafe(|| passes.run(&work, &shared.stop)));
        if matches!(ran, Ok(Ok(()))) {
            retry = None;
            continue;
        }
        unsent = work;
        // Each failure arms one retry, and the retry's own failure arms none: the next save, push
        // or reconnect sends the work.
        retry = (!retrying).then_some(RETRY);
    }
}

fn listen(shared: &Shared, link: &dyn Link) {
    let mut delay = BACKOFF;
    let mut first = true;
    let team = || Work {
        team: true,
        ..Work::default()
    };
    while !shared.stopped() {
        match link.connect() {
            Ok(socket) => {
                // Under the lock, so a stop either closes this socket or is seen here.
                let mut held = lock(&shared.socket);
                if shared.stopped() {
                    socket.close();
                    return;
                }
                *held = Some(Arc::clone(&socket));
                drop(held);
                // The first connection is covered by the pass asked for at start.
                if !first {
                    shared.ask(Work {
                        full: true,
                        ..Work::default()
                    });
                }
                let proven = read(shared, link, &*socket);
                *lock(&shared.socket) = None;
                if !proven {
                    // A proof refused: the team log says whether this computer was removed.
                    shared.ask(team());
                } else if link.steady() {
                    delay = BACKOFF;
                }
            }
            // A refused upgrade reads as an unreachable relay, and a computer the team removed is
            // refused: the team log says which.
            Err(Offline) => shared.ask(team()),
        }
        first = false;
        if shared.stopped() {
            return;
        }
        shared.waiters.backoff.wait(Some(delay));
        delay = (delay * 2).min(MOST_BACKOFF);
    }
}

/// Reads the socket until it ends, and says whether the relay took the proof, which it shows by
/// sending the heads. It proves from here, the one thread that reads.
fn read(shared: &Shared, link: &dyn Link, socket: &dyn Pushes) -> bool {
    let mut proven = false;
    while let Ok(message) = socket.next() {
        let work = match message {
            ServerMsg::Challenge(challenge) => {
                if socket.prove(link.prove(challenge)).is_err() {
                    break;
                }
                continue;
            }
            ServerMsg::Heads(heads) => {
                proven = true;
                Work {
                    moved: heads.into_iter().collect(),
                    ..Work::default()
                }
            }
            ServerMsg::Head(log, head) => Work {
                moved: BTreeMap::from([(log, head)]),
                ..Work::default()
            },
            ServerMsg::Recovery(_) => Work {
                team: true,
                ..Work::default()
            },
        };
        shared.ask(work);
    }
    proven
}
