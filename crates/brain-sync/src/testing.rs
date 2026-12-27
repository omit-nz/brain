//! The fakes of the seams, so the sync threads are tested with no network, no timer and no system
//! store: a transport that records and answers from a script, a socket that pushes from a queue, a
//! waiter whose time is moved by the test, and secrets held in memory.

use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

use brain_wire::{Id, Prove, Request, Response, ServerMsg};
use zeroize::Zeroizing;

use crate::keys::{Access, Keys, Secrets};
use crate::log::{Local, Pulled, Pushed, SyncError};
pub use crate::log::{MOST, Most};
use crate::state::State;
use crate::transport::{Offline, Pushes, Transport};
use crate::waiter::{Waiter, Woken};

/// `pull` held to bounds a test makes small.
pub fn pull_within(
    state: &State,
    transport: &dyn Transport,
    access: &Access,
    log: Id,
    keys: &Keys,
    most: Most,
) -> Result<Pulled, SyncError> {
    crate::log::pull_within(state, transport, access, log, keys, most)
}

/// `push` held to bounds a test makes small.
#[allow(clippy::too_many_arguments)]
pub fn push_within(
    state: &State,
    transport: &dyn Transport,
    access: &Access,
    log: Id,
    keys: &Keys,
    changes: &[Local],
    may_go: &dyn Fn(Id) -> bool,
    most: Most,
) -> Result<Pushed, SyncError> {
    crate::log::push_within(state, transport, access, log, keys, changes, may_go, most)
}

/// Answers each request from a script and keeps every one it was sent, so a test can say what
/// left the computer.
#[derive(Default)]
pub struct FakeTransport {
    pub sent: Mutex<Vec<Request>>,
    pub replies: Mutex<Vec<Result<Response, Offline>>>,
}

impl Transport for FakeTransport {
    fn send(&self, req: Request) -> Result<Response, Offline> {
        self.sent.lock().expect("lock").push(req);
        let mut replies = self.replies.lock().expect("lock");
        if replies.is_empty() {
            return Err(Offline);
        }
        replies.remove(0)
    }
}

/// A socket that is told what to push, and keeps what it was proven with. `next` blocks on an
/// empty queue until `push` or `close`; after `close` every `next` is `Err(Offline)`, queued or not.
#[derive(Default)]
pub struct FakePushes {
    pub proved: Mutex<Vec<Prove>>,
    pub queue: Mutex<Vec<Result<ServerMsg, Offline>>>,
    /// How many threads are blocked in `next`, so a test closes only once one is.
    pub blocked: AtomicUsize,
    /// Run by `next` after it has found the queue empty and not closed and before it waits, so a
    /// test can land a `close` in the one place a lost wake could happen. It runs with the queue
    /// lock held, so it must not call `close` or `push` itself: it starts another thread that
    /// does, and `close` then waits for the lock until `next` is waiting.
    pub in_window: Mutex<Option<Window>>,
    closed: AtomicBool,
    arrived: Condvar,
}

/// What `FakePushes::in_window` holds.
pub type Window = Box<dyn Fn(&FakePushes) + Send + Sync>;

impl FakePushes {
    /// Queues what the next `next` returns.
    pub fn push(&self, msg: Result<ServerMsg, Offline>) {
        self.queue.lock().expect("lock").push(msg);
        self.arrived.notify_all();
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }
}

impl Pushes for FakePushes {
    fn prove(&self, proof: Prove) -> Result<(), Offline> {
        if self.is_closed() {
            return Err(Offline);
        }
        self.proved.lock().expect("lock").push(proof);
        Ok(())
    }

    fn next(&self) -> Result<ServerMsg, Offline> {
        let mut queue = self.queue.lock().expect("lock");
        loop {
            if self.closed.load(Ordering::SeqCst) {
                return Err(Offline);
            }
            if !queue.is_empty() {
                return queue.remove(0);
            }
            if let Some(window) = self.in_window.lock().expect("lock").as_ref() {
                window(self);
            }
            self.blocked.fetch_add(1, Ordering::SeqCst);
            queue = self.arrived.wait(queue).expect("lock");
            self.blocked.fetch_sub(1, Ordering::SeqCst);
        }
    }

    fn close(&self) {
        // Under the queue's lock, so a `next` between its check and its wait cannot miss it.
        let _queue = self.queue.lock().expect("lock");
        self.closed.store(true, Ordering::SeqCst);
        self.arrived.notify_all();
    }
}

/// Long enough that only a thread that will never wait is past it, so its test fails and says so.
const HUNG: Duration = Duration::from_secs(10);

/// A waiter that moves only when the test says: it counts every wake and every wait, and `advance`
/// ends the waits whose timeout has passed.
#[derive(Default)]
pub struct InjectedWaiter {
    pub wakes: Mutex<usize>,
    pub waits: Mutex<Vec<Option<Duration>>>,
    time: Mutex<Time>,
    moved: Condvar,
}

#[derive(Default)]
struct Time {
    now: Duration,
    woken: bool,
    began: usize,
}

impl InjectedWaiter {
    /// Moves time forward by `by`.
    pub fn advance(&self, by: Duration) {
        self.time.lock().expect("lock").now += by;
        self.moved.notify_all();
    }

    /// Blocks the test until the `n`th wait has begun, and returns the timeout it was given.
    pub fn await_wait(&self, n: usize) -> Option<Duration> {
        let time = self.time.lock().expect("lock");
        let (time, late) = self
            .moved
            .wait_timeout_while(time, HUNG, |time| time.began < n)
            .expect("lock");
        drop(time);
        assert!(!late.timed_out(), "wait {n} never began");
        self.waits.lock().expect("lock")[n - 1]
    }
}

impl Waiter for InjectedWaiter {
    fn wait(&self, timeout: Option<Duration>) -> Woken {
        let mut time = self.time.lock().expect("lock");
        let until = timeout.map(|t| time.now + t);
        self.waits.lock().expect("lock").push(timeout);
        time.began += 1;
        self.moved.notify_all();
        loop {
            if std::mem::take(&mut time.woken) {
                return Woken::Signalled;
            }
            if until.is_some_and(|until| time.now >= until) {
                return Woken::TimedOut;
            }
            time = self.moved.wait(time).expect("lock");
        }
    }

    fn wake(&self) {
        *self.wakes.lock().expect("lock") += 1;
        self.time.lock().expect("lock").woken = true;
        self.moved.notify_all();
    }
}

/// Secrets held in memory, for a test that has no system store.
#[derive(Default)]
pub struct MemorySecrets {
    pub items: Mutex<HashMap<String, Vec<u8>>>,
}

impl Secrets for MemorySecrets {
    fn store(&self, name: &str, secret: &[u8]) -> io::Result<()> {
        self.items
            .lock()
            .expect("no holder panicked")
            .insert(name.to_string(), secret.to_vec());
        Ok(())
    }

    fn load(&self, name: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        let items = self.items.lock().expect("no holder panicked");
        Ok(items.get(name).cloned().map(Zeroizing::new))
    }

    fn forget(&self, name: &str) -> io::Result<()> {
        self.items.lock().expect("no holder panicked").remove(name);
        Ok(())
    }
}
