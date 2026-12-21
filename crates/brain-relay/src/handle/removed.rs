//! What a removed computer reports, and what owners read of it.

use brain_wire::{Refused, Request, Right};

use super::{Then, access};
use crate::route::Route;
use crate::sql::{Result, Sql};

/// `POST /removed`: one sealed receipt, taken only from a key this log lists as `Removed`; a
/// second replaces the first. Nothing is stored until Task 14.
pub fn post_receipt(db: &dyn Sql, now_ms: u64, route: &Route, req: &Request) -> Result<Then> {
    let _ = route;
    Ok(access::refuse(match access::admit(db, now_ms, req)? {
        Ok((_, Right::Removed { .. })) => Refused::NotFound,
        Ok(_) => Refused::Unlisted,
        Err(refused) => refused,
    }))
}

/// `GET /removed`, Admin: the receipts and the relay's own record of each removal. There are none
/// until Task 14.
pub fn get_receipts(db: &dyn Sql, now_ms: u64, route: &Route, req: &Request) -> Result<Then> {
    let _ = route;
    Ok(access::refuse(match access::admit(db, now_ms, req)? {
        Ok((_, Right::Admin)) => Refused::NotFound,
        Ok(_) => Refused::Unlisted,
        Err(refused) => refused,
    }))
}

/// Records, once, the first request a removed key made after its removal was refused.
pub fn note_refused(db: &dyn Sql, now_ms: u64, key: &[u8; 32]) -> Result<()> {
    let _ = (db, now_ms, key);
    todo!("Task 14")
}
