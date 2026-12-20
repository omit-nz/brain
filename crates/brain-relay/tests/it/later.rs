//! The ticket check, joining and recovery of the relay as the plan freezes them: the limits it
//! states, and the signatures. Nothing here calls any of it.

use brain_relay::front::admit;
use brain_relay::join::{self, HOLD_MS, MESSAGE_CAP, MOST_OPEN};
use brain_relay::recovery::{self, DELAY_MS};
use brain_relay::sql::Result;
use brain_relay::{Route, Sql, Then};
use brain_wire::{Refused, Request};
use ed25519_dalek::VerifyingKey;

#[test]
fn the_front_worker_checks_the_ticket_against_the_path() {
    let _: fn(&Request, &Route, &VerifyingKey, u64) -> std::result::Result<(), Refused> = admit;
}

#[test]
fn joining_and_recovery_keep_the_limits_the_plan_states() {
    assert_eq!(MOST_OPEN, 5);
    assert_eq!(MESSAGE_CAP, 16384);
    assert_eq!(HOLD_MS, 24 * 60 * 60 * 1000);
    assert_eq!(DELAY_MS, 72 * 60 * 60 * 1000);
    let _: fn(&dyn Sql, u64) -> Result<bool> = recovery::released;
    let _: fn(&dyn Sql, u64) -> Result<Then> = join::list;
}
