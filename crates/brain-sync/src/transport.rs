//! The seams to the network: what carries a request, and what the relay's socket pushes. The
//! client crate holds no HTTP client; `brain` provides both.

use brain_wire::{Prove, Request, Response, ServerMsg};

/// The relay could not be reached, or did not answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the relay could not be reached")]
pub struct Offline;

/// Shared by the threads that upload blobs side by side.
pub trait Transport: Sync {
    fn send(&self, req: Request) -> Result<Response, Offline>;
}

/// The team object's socket. A push is only a hint: nothing is believed until the pulled entries
/// verify.
pub trait Pushes: Send + Sync {
    /// Answers the socket's challenge with a key of this computer.
    fn prove(&self, proof: Prove) -> Result<(), Offline>;

    /// Blocks until the relay pushes something, with no timer of its own.
    fn next(&self) -> Result<ServerMsg, Offline>;

    /// Ends the socket from another thread: a `next` blocked on it, and every `next` after, is
    /// `Err(Offline)`. `off`, `leave`, a removal and a daemon stop go through it. A dropped network
    /// also reads `Err(Offline)`, so a thread that backs off and reconnects on `Offline` ends on
    /// `close` only if it also keeps a stop flag of its own and checks it before it reconnects.
    fn close(&self);
}
