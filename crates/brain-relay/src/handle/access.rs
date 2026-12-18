//! Who may do what in a log, and the team object's side of the socket.

use brain_wire::{Head, Id, Prove, Request};

use super::Then;
use crate::route::Route;
use crate::sql::{Result, Sql};

/// `GET /access`, Admin: the list as it stands.
pub fn get_access(db: &dyn Sql, now_ms: u64, route: &Route, req: &Request) -> Result<Then> {
    let _ = (db, now_ms, route, req);
    todo!("Task 5")
}

/// Whether `key` is Admin on this log now. The shell asks the team object before a folder log's
/// first commit.
pub fn is_admin(db: &dyn Sql, now_ms: u64, key: &[u8; 32]) -> Result<bool> {
    let _ = (db, now_ms, key);
    todo!("Task 5")
}

/// The key a socket proved, or none when the signature is not over this challenge.
pub fn prove(challenge: [u8; 32], proof: &Prove) -> Option<[u8; 32]> {
    let _ = (challenge, proof);
    todo!("Task 5")
}

/// The logs a proven key may read and where each one's head is: all the socket is told.
pub fn visible(db: &dyn Sql, now_ms: u64, proven: [u8; 32]) -> Result<Vec<(Id, Head)>> {
    let _ = (db, now_ms, proven);
    todo!("Task 5")
}
