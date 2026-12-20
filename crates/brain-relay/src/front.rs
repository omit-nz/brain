//! What the front Worker checks before it makes or wakes any object: the ticket, against the
//! organisation in the path. The rate limit by address is the shell's own.

use ed25519_dalek::VerifyingKey;

use brain_wire::{Refused, Request};

use crate::route::Route;

/// Whether the request's ticket is one the account service signed for the path's organisation. A
/// genuine ticket past its end still reads the team log, opens the socket and posts a receipt, so
/// a computer whose tickets stopped can still learn it was removed; the access list admits it.
pub fn admit(
    req: &Request,
    route: &Route,
    ticket_key: &VerifyingKey,
    now_ms: u64,
) -> Result<(), Refused> {
    let _ = (req, route, ticket_key, now_ms);
    todo!("Task 6")
}
