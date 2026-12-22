//! The recovery of a team, which the relay delays. The delay is relay
//! policy: secrecy rests on the kit itself.

use brain_wire::{RecoveryAct, RecoveryState};

use crate::handle::Then;
use crate::sql::{Result, Sql};

/// A release is taken no sooner than this after a start, on the relay's clock: 72 hours.
pub const DELAY_MS: u64 = 259_200_000;

/// `POST /recovery`. Taken on the team log only, so every start is announced.
pub fn act(db: &dyn Sql, now_ms: u64, signer: [u8; 32], act: RecoveryAct) -> Result<Then> {
    let _ = (db, now_ms, signer, act);
    todo!("Task 16")
}

/// `GET /recovery`: whether a recovery waits and when its release is first taken.
pub fn state(db: &dyn Sql, now_ms: u64) -> Result<RecoveryState> {
    let _ = (db, now_ms);
    todo!("Task 16")
}

/// Whether the delay has passed, so the recovery key alone may post one `/owners`.
pub fn released(db: &dyn Sql, now_ms: u64) -> Result<bool> {
    let _ = (db, now_ms);
    todo!("Task 16")
}
