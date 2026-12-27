//! The only way a sync thread waits. A thread blocks until it is woken, or, where it has a retry
//! or a backoff to keep, until a timeout; a source rule refuses any other sleep or timed receive
//! in the sync modules. Behind this a test moves time by a day and counts every wake.

use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

/// Why a wait ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Woken {
    /// `wake` was called.
    Signalled,
    /// The timeout passed first.
    TimedOut,
}

pub trait Waiter: Send + Sync {
    /// Blocks until `wake` is called or, when `timeout` is given, until it has passed. With none,
    /// the thread wakes on no timer.
    fn wait(&self, timeout: Option<Duration>) -> Woken;

    /// Wakes the thread waiting, or the next to wait when none does.
    fn wake(&self);
}

/// The `Waiter` of the running program: a condition variable, and the one place in team sync that
/// waits with a timeout.
#[derive(Default)]
pub struct Timer {
    woken: Mutex<bool>,
    rang: Condvar,
}

impl Waiter for Timer {
    fn wait(&self, timeout: Option<Duration>) -> Woken {
        // Poison is passed over: the flag is one bool, whole whatever panicked.
        let woken = self.woken.lock().unwrap_or_else(PoisonError::into_inner);
        let asleep = |woken: &mut bool| !*woken;
        let mut woken = match timeout {
            Some(timeout) => {
                self.rang
                    .wait_timeout_while(woken, timeout, asleep)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0
            }
            None => self
                .rang
                .wait_while(woken, asleep)
                .unwrap_or_else(PoisonError::into_inner),
        };
        match std::mem::take(&mut *woken) {
            true => Woken::Signalled,
            false => Woken::TimedOut,
        }
    }

    fn wake(&self) {
        *self.woken.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.rang.notify_one();
    }
}
