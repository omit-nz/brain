//! The fakes of the seams, so the sync threads are tested with no network, no timer and no system
//! store: a transport that records and answers from a script, a socket that pushes from a queue, a
//! waiter whose time is moved by the test, and secrets held in memory.

use std::collections::HashMap;
use std::io;
use std::sync::Mutex;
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

/// A socket that is told what to push, and keeps what it was proven with.
#[derive(Default)]
pub struct FakePushes {
    pub proved: Mutex<Vec<Prove>>,
    pub queue: Mutex<Vec<Result<ServerMsg, Offline>>>,
}

impl Pushes for FakePushes {
    fn prove(&self, proof: Prove) -> Result<(), Offline> {
        let _ = proof;
        todo!("Task 11")
    }

    fn next(&self) -> Result<ServerMsg, Offline> {
        todo!("Task 11")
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
        let _ = (name, secret);
        todo!("Task 9")
    }

    fn load(&self, name: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        let _ = name;
        todo!("Task 9")
    }

    fn forget(&self, name: &str) -> io::Result<()> {
        let _ = name;
        todo!("Task 9")
    }
}
