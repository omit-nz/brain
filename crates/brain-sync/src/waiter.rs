//! The only way a sync thread waits. A thread blocks until it is woken, or, where it has a retry
//! or a backoff to keep, until a timeout; a source rule refuses any other sleep or timed receive
//! in the sync modules. Behind this a test moves time by a day and counts every wake.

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
