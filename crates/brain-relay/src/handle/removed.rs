//! What a removed computer reports, and what owners read of it.

use brain_wire::{
    KeyAt, MOST_RECEIPT_BYTES, ReceiptBody, Receipts, Refused, Request, Response, Right, Wire,
};

use super::{Then, access, room, store};
use crate::route::Route;
use crate::sql::{Result, Sql};

/// `POST /removed`: one sealed receipt, taken only from a key this log lists as `Removed`; a
/// second replaces the first. The relay cannot open it and does not try.
pub fn post_receipt(db: &dyn Sql, now_ms: u64, route: &Route, req: &Request) -> Result<Then> {
    let _ = route;
    let signed = match access::admit(db, now_ms, req)? {
        Ok((signed, Right::Removed { .. })) => signed,
        Ok(_) => return Ok(access::refuse(Refused::Unlisted)),
        Err(refused) => return Ok(access::refuse(refused)),
    };
    // Bounded before it is decoded.
    if req.body.len() > MOST_RECEIPT_BYTES + 4 {
        return Ok(access::refuse(Refused::TooLarge));
    }
    let receipt = match ReceiptBody::from_bytes(&req.body) {
        Ok(receipt) => receipt,
        Err(refused) => return Ok(access::refuse(refused)),
    };
    let bytes = receipt.sealed.len() as u64;
    if !room::take(db, now_ms, &signed.key, req.body.len() as u64, bytes)? {
        return Ok(access::refuse(Refused::Rate));
    }
    let args = [
        store::blob(&signed.key),
        store::int(now_ms),
        store::blob(&receipt.sealed),
    ];
    // Deleted first, as a row that is replaced is not counted out of `size`.
    db.exec("DELETE FROM receipts WHERE key = ?", &args[..1])?;
    db.exec(
        "INSERT INTO receipts(key, arrived, body) VALUES(?, ?, ?)",
        &args,
    )?;
    signed.remember(db, now_ms)?;
    Ok(Then::Reply(Response {
        status: 200,
        body: Vec::new(),
    }))
}

/// `GET /removed`, Admin: the receipts and the relay's own record of each removal.
pub fn get_receipts(db: &dyn Sql, now_ms: u64, route: &Route, req: &Request) -> Result<Then> {
    let _ = route;
    let signed = match access::admit(db, now_ms, req)? {
        Ok((signed, Right::Admin)) => signed,
        Ok(_) => return Ok(access::refuse(Refused::Unlisted)),
        Err(refused) => return Ok(access::refuse(refused)),
    };
    signed.remember(db, now_ms)?;
    let rows = db.exec(
        "SELECT arrived, body FROM receipts ORDER BY arrived, key",
        &[],
    )?;
    let receipts = rows
        .iter()
        .map(|row| {
            let sealed = store::as_bytes(&row[1])?.to_vec();
            Ok((store::as_u64(&row[0])?, ReceiptBody { sealed }))
        })
        .collect::<Result<_>>()?;
    Ok(access::reply(
        200,
        &Receipts {
            receipts,
            removed: keys_at(db, "removed")?,
            first_refused: keys_at(db, "refused")?,
        },
    ))
}

fn keys_at(db: &dyn Sql, table: &str) -> Result<Vec<KeyAt>> {
    let sql = format!("SELECT key, until_seq, at FROM {table} ORDER BY at, key, until_seq");
    db.exec(&sql, &[])?
        .iter()
        .map(|row| {
            Ok(KeyAt {
                key: store::as_array(&row[0])?,
                until_seq: store::as_u64(&row[1])?,
                at_ms: store::as_u64(&row[2])?,
            })
        })
        .collect()
}

/// Records, once, the first request a removed key made after its removal was refused. Each
/// removal of a key, by its `until_seq`, has its own; a key that is not `Removed` now records
/// nothing, so an unlisted request leaves no row.
pub fn note_refused(db: &dyn Sql, now_ms: u64, key: &[u8; 32]) -> Result<()> {
    if !store::made(db)? {
        return Ok(());
    }
    let Some(Right::Removed { until_seq, .. }) = access::right_of(db, now_ms, key)? else {
        return Ok(());
    };
    let args = [store::blob(key), store::int(until_seq), store::int(now_ms)];
    db.exec(
        "INSERT OR IGNORE INTO refused(key, until_seq, at) VALUES(?, ?, ?)",
        &args,
    )?;
    Ok(())
}
