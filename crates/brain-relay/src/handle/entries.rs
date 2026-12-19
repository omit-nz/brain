//! The entries of a log and the blobs they name.

use brain_wire::Request;

use super::Then;
use crate::route::Route;
use crate::sql::{Result, Sql};

/// `POST /entries`: the whole commit is checked, then written in one transaction with its access
/// list. A byte identical resend is accepted. No entry is more than `MOST_ENTRY_BYTES`.
pub fn post_entries(
    db: &dyn Sql,
    now_ms: u64,
    route: &Route,
    req: &Request,
    creator_is_team_admin: bool,
) -> Result<Then> {
    let _ = (db, now_ms, route, req, creator_is_team_admin);
    todo!("Task 5")
}

/// `GET /entries?after={seq}`, a page of entries.
pub fn get_entries(db: &dyn Sql, now_ms: u64, route: &Route, req: &Request) -> Result<Then> {
    let _ = (db, now_ms, route, req);
    todo!("Task 5")
}

/// `POST /b`: at most `MOST_BLOBS` blobs and `MOST_BLOB_BYTES` bytes, Write.
pub fn post_blobs(db: &dyn Sql, now_ms: u64, route: &Route, req: &Request) -> Result<Then> {
    let _ = (db, now_ms, route, req);
    todo!("Task 5")
}

/// `POST /b/get`: at most `MOST_BLOBS` blobs and `MOST_BLOB_BYTES` bytes, Read, through a log that
/// holds them.
pub fn get_blobs(db: &dyn Sql, now_ms: u64, route: &Route, req: &Request) -> Result<Then> {
    let _ = (db, now_ms, route, req);
    todo!("Task 5")
}
