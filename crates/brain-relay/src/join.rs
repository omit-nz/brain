//! The message store of joining: a request, the challenge, the reveal, the welcome and the proof
//! of a good `done`, each held sealed. The relay reads none of their contents.

use brain_wire::{
    JoinChallenge, JoinDone, JoinHold, JoinRefuse, JoinRequest, JoinReveal, JoinWelcome,
};

use crate::handle::Then;
use crate::sql::{Result, Sql};

/// The most requests open at once on a team log.
pub const MOST_OPEN: usize = 5;

/// The most one join message may be.
pub const MESSAGE_CAP: usize = 16384;

/// How long an approver may hold a request open while a second owner is asked.
pub const HOLD_MS: u64 = 86_400_000;

/// `POST /join`: a ticket and a signature by the joiner's key open request `n`.
pub fn open(db: &dyn Sql, now_ms: u64, signer: [u8; 32], request: &JoinRequest) -> Result<Then> {
    let _ = (db, now_ms, signer, request);
    todo!("Task 10")
}

/// `GET /join/{n}`, only to the key that opened request `n`.
pub fn state(db: &dyn Sql, now_ms: u64, signer: [u8; 32], n: u64) -> Result<Then> {
    let _ = (db, now_ms, signer, n);
    todo!("Task 10")
}

/// The open requests an Admin reads.
pub fn list(db: &dyn Sql, now_ms: u64) -> Result<Then> {
    let _ = (db, now_ms);
    todo!("Task 10")
}

/// An Admin's challenge; the relay records the challenger's key.
pub fn challenge(
    db: &dyn Sql,
    now_ms: u64,
    signer: [u8; 32],
    n: u64,
    challenge: &JoinChallenge,
) -> Result<Then> {
    let _ = (db, now_ms, signer, n, challenge);
    todo!("Task 10")
}

/// The joiner's reveal, only from the key that opened the request.
pub fn reveal(
    db: &dyn Sql,
    now_ms: u64,
    signer: [u8; 32],
    n: u64,
    reveal: &JoinReveal,
) -> Result<Then> {
    let _ = (db, now_ms, signer, n, reveal);
    todo!("Task 10")
}

/// An Admin's welcome.
pub fn welcome(
    db: &dyn Sql,
    now_ms: u64,
    signer: [u8; 32],
    n: u64,
    welcome: &JoinWelcome,
) -> Result<Then> {
    let _ = (db, now_ms, signer, n, welcome);
    todo!("Task 10")
}

/// The joiner's `done`, only from the key that opened the request.
pub fn done(db: &dyn Sql, now_ms: u64, signer: [u8; 32], n: u64, done: &JoinDone) -> Result<Then> {
    let _ = (db, now_ms, signer, n, done);
    todo!("Task 10")
}

/// An Admin ending a request.
pub fn refuse(
    db: &dyn Sql,
    now_ms: u64,
    signer: [u8; 32],
    n: u64,
    refuse: JoinRefuse,
) -> Result<Then> {
    let _ = (db, now_ms, signer, n, refuse);
    todo!("Task 10")
}

/// `POST /join/{n}/hold`, Admin: keeps the request open for `HOLD_MS`.
pub fn hold(db: &dyn Sql, now_ms: u64, signer: [u8; 32], n: u64, hold: JoinHold) -> Result<Then> {
    let _ = (db, now_ms, signer, n, hold);
    todo!("Task 10")
}
