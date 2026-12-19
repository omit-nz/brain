//! The two threads of team sync: one runs the passes, one reads the relay's socket. Neither is
//! the caller's, so a save never waits for the relay, and neither wakes on a timer unless a send
//! failed or the socket is down.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use brain_wire::{Head, Id, Prove, ServerMsg};

use crate::transport::{Offline, Pushes};
use crate::waiter::{Waiter, Woken};

/// How long a changed file is left alone before a pass reads it: the hook that marks an agent's
/// write runs just after the save.
pub const SETTLE: Duration = Duration::from_secs(2);
/// How many further saves restart the settling before the pass runs anyway.
const MOST_SETTLES: u32 = 5;
/// How long after a failed pass it is tried once more.
pub const RETRY: Duration = Duration::from_secs(60);
/// The first wait before the socket is opened again, doubled each time up to `MOST_BACKOFF`.
pub const BACKOFF: Duration = Duration::from_secs(1);
pub const MOST_BACKOFF: Duration = Duration::from_secs(5 * 60);

/// What one pass is asked to do.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Work {
    /// Everything, local changes included: at start and after a reconnect.
    pub full: bool,
    /// A note in a shared folder was saved.
    pub saved: bool,
    /// The team log is to be pulled.
    pub team: bool,
    /// The heads the relay pushed, by log.
    pub moved: BTreeMap<Id, Head>,
}

impl Work {
    fn add(&mut self, more: Work) {
        self.full |= more.full;
        self.saved |= more.saved;
        self.team |= more.team;
        for (log, head) in more.moved {
            let held = self.moved.entry(log).or_insert(head);
            if head.seq > held.seq {
                *held = head;
            }
        }
    }
}

/// A pass that did not finish, so its work is still to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unsent;

/// What the threads do, which the caller provides.
pub trait Passes: Send + Sync {
    fn run(&self, work: &Work) -> Result<(), Unsent>;
}

/// The relay's socket, as the threads open it.
pub trait Link: Send + Sync {
    fn connect(&self) -> Result<Arc<dyn Pushes>, Offline>;
    /// The answer to the socket's challenge.
    fn prove(&self, challenge: [u8; 32]) -> Prove;
}

struct Shared {
    pending: Mutex<Work>,
    stop: AtomicBool,
    /// Wakes the thread that runs the passes.
    work: Arc<dyn Waiter>,
    /// Times the socket's backoff; woken only to stop.
    backoff: Arc<dyn Waiter>,
    socket: Mutex<Option<Arc<dyn Pushes>>>,
}

/// A value here is whole after a panic elsewhere: each is replaced, never half written.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn ask(&self, work: Work) {
        lock(&self.pending).add(work);
        self.work.wake();
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }
}

/// The running threads. Dropping it tells both to end and waits for neither.
pub struct Threads {
    shared: Arc<Shared>,
    handles: Vec<JoinHandle<()>>,
}

impl Threads {
    /// Starts both threads and asks for a full pass.
    pub fn start(
        passes: Arc<dyn Passes>,
        link: Arc<dyn Link>,
        work: Arc<dyn Waiter>,
        backoff: Arc<dyn Waiter>,
    ) -> std::io::Result<Threads> {
        let shared = Arc::new(Shared {
            pending: Mutex::default(),
            stop: AtomicBool::new(false),
            work,
            backoff,
            socket: Mutex::new(None),
        });
        let mut threads = Threads {
            shared: Arc::clone(&shared),
            handles: Vec::new(),
        };
        shared.ask(Work {
            full: true,
            ..Work::default()
        });
        let runs = Arc::clone(&shared);
        threads.handles.push(
            thread::Builder::new()
                .name("sync-pass".into())
                .spawn(move || run(&runs, &*passes))?,
        );
        threads.handles.push(
            thread::Builder::new()
                .name("sync-socket".into())
                .spawn(move || listen(&shared, &*link))?,
        );
        Ok(threads)
    }

    /// A note was saved. It returns at once, whatever a pass is doing.
    pub fn saved(&self) {
        self.shared.ask(Work {
            saved: true,
            ..Work::default()
        });
    }

    /// Ends both threads and waits for them: `off`, `leave`, a removal and a daemon stop.
    pub fn stop(mut self) {
        self.end();
        for handle in self.handles.drain(..) {
            // A thread that panicked has ended, which is all this asks of it.
            let _ = handle.join();
        }
    }

    fn end(&self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        if let Some(socket) = lock(&self.shared.socket).as_ref() {
            socket.close();
        }
        self.shared.work.wake();
        self.shared.backoff.wake();
    }
}

impl Drop for Threads {
    fn drop(&mut self) {
        self.end();
    }
}

fn run(shared: &Shared, passes: &dyn Passes) {
    // Work a pass failed at, kept for the next.
    let mut unsent = Work::default();
    let mut retry = None;
    let mut retried = false;
    loop {
        let woken = shared.work.wait(retry);
        if shared.stopped() {
            return;
        }
        let pending = lock(&shared.pending);
        let asked = *pending != Work::default();
        let settles = pending.full || pending.saved;
        drop(pending);
        // A wake with nothing to do was already served by the pass before.
        if !asked && woken == Woken::Signalled {
            continue;
        }
        if settles {
            for _ in 0..=MOST_SETTLES {
                if shared.work.wait(Some(SETTLE)) == Woken::TimedOut || shared.stopped() {
                    break;
                }
            }
            if shared.stopped() {
                return;
            }
        }
        let mut work = std::mem::take(&mut unsent);
        work.add(std::mem::take(&mut *lock(&shared.pending)));
        if passes.run(&work).is_ok() {
            retry = None;
            retried = false;
            continue;
        }
        unsent = work;
        // One retry for a failure. After it, the next save, push or reconnect sends the work.
        if woken == Woken::TimedOut && retry.is_some() {
            retried = true;
        }
        retry = (!retried).then_some(RETRY);
    }
}

fn listen(shared: &Shared, link: &dyn Link) {
    let mut delay = BACKOFF;
    let mut first = true;
    while !shared.stopped() {
        match link.connect() {
            Ok(socket) => {
                // Under the lock, so a stop either closes this socket or is seen here.
                let mut held = lock(&shared.socket);
                if shared.stopped() {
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
                read(shared, link, &*socket, &mut delay);
                *lock(&shared.socket) = None;
            }
            // A refused upgrade reads as an unreachable relay, and a computer the team removed is
            // refused: the team log says which.
            Err(Offline) => shared.ask(Work {
                team: true,
                ..Work::default()
            }),
        }
        first = false;
        if shared.stopped() {
            return;
        }
        shared.backoff.wait(Some(delay));
        delay = (delay * 2).min(MOST_BACKOFF);
    }
}

/// Reads the socket until it ends. It proves from here, the one thread that reads.
fn read(shared: &Shared, link: &dyn Link, socket: &dyn Pushes, delay: &mut Duration) {
    while let Ok(message) = socket.next() {
        let work = match message {
            ServerMsg::Challenge(challenge) => {
                if socket.prove(link.prove(challenge)).is_err() {
                    return;
                }
                continue;
            }
            // The relay answers a proof with the heads, so the backoff starts over only here.
            ServerMsg::Heads(heads) => {
                *delay = BACKOFF;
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
}
