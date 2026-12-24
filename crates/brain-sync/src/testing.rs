//! The fakes of the seams, so the sync threads are tested with no network, no timer and no system
//! store: a transport that records and answers from a script, a socket that pushes from a queue, a
//! waiter whose time is moved by the test, and secrets held in memory.

use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

use brain_wire::{Prove, Request, Response, ServerMsg};
use zeroize::Zeroizing;

use crate::keys::Secrets;
use crate::transport::{Offline, Pushes, Transport};
use crate::waiter::{Waiter, Woken};

/// Answers each request from a script and keeps every one it was sent, so a test can say what
/// left the computer.
#[derive(Default)]
pub struct FakeTransport {
    pub sent: Mutex<Vec<Request>>,
    pub replies: Mutex<Vec<Result<Response, Offline>>>,
}

impl Transport for FakeTransport {
    fn send(&self, req: Request) -> Result<Response, Offline> {
        let _ = req;
        todo!("Task 7")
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
        let _ = proof;
        todo!("Task 11")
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

/// A waiter that moves only when the test says: it counts every wake and every wait, and `advance`
/// ends the waits whose timeout has passed.
#[derive(Default)]
pub struct InjectedWaiter {
    pub wakes: Mutex<usize>,
    pub waits: Mutex<Vec<Option<Duration>>>,
}

impl InjectedWaiter {
    /// Moves time forward by `by`.
    pub fn advance(&self, by: Duration) {
        let _ = by;
        todo!("Task 11")
    }
}

impl Waiter for InjectedWaiter {
    fn wait(&self, timeout: Option<Duration>) -> Woken {
        let _ = timeout;
        todo!("Task 11")
    }

    fn wake(&self) {
        todo!("Task 11")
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
