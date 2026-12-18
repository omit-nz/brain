//! A team removal cutting a key from every log that lists it, and the reports that tell the team
//! object which logs list whom. Both are kept in `outbox` until acknowledged.

use brain_wire::{Cut, Id, Report};

use crate::sql::{Result, Sql};

/// Treats `cut.key` as `Removed` at the head the log has now, or lifts that when `restore` is set.
/// A `Cut` older than one already applied for the key is ignored.
pub fn cut(db: &dyn Sql, now_ms: u64, cut: &Cut) -> Result<()> {
    let _ = (db, now_ms, cut);
    todo!("Task 5")
}

/// The team object taking a log's report: a late older report never lowers a head or restores a
/// reader, and a log that lists a key already cut is owed its `Cut`.
pub fn take_report(db: &dyn Sql, report: &Report) -> Result<()> {
    let _ = (db, report);
    todo!("Task 5")
}

/// What is owed and unacknowledged: `(id, destination log, body)`.
pub fn pending(db: &dyn Sql) -> Result<Vec<(u64, Id, Vec<u8>)>> {
    let _ = db;
    todo!("Task 5")
}

/// The destination took the outbox row `id`.
pub fn acked(db: &dyn Sql, id: u64) -> Result<()> {
    let _ = (db, id);
    todo!("Task 5")
}
