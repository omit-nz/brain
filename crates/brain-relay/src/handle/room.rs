//! How much one log takes, so that no writer fills an object that holds at most 10 GB, and an
//! owner always has room to put a full one right.

use super::store;
use crate::sql::{Result, Sql};

const DAY_MS: u64 = 24 * 60 * 60 * 1000;

/// What one key may send to one log in a day, by the relay's clock.
const DAY_BYTES: u64 = 1 << 30;

/// What a log holds before it takes nothing more. A folder is written to by cuts as well, each
/// matched by a row of the team log, so two of these fit one object.
const LOG_BYTES: u64 = 4 << 30;

/// What the keys an `/owners` names may write past that, together. A rotation is under 1 MB.
const NEW_ROOM: u64 = 64 << 20;

/// What a row that is no entry is counted as, in `size` and here.
pub(crate) const ROW_BYTES: u64 = 100;

/// Whether `key` may send `sent` bytes that add `grows` to the log, and if so counts them.
pub(crate) fn take(
    db: &dyn Sql,
    now_ms: u64,
    key: &[u8; 32],
    sent: u64,
    grows: u64,
) -> Result<bool> {
    let day = now_ms / DAY_MS;
    let of = [store::blob(key)];
    let sql = "SELECT bytes FROM spent WHERE key = ? AND day = ?";
    let spent = store::first(db, sql, &[of[0].clone(), store::int(day)])?;
    let spent = sent + spent.map_or(Ok(0), |row| store::as_u64(&row[0]))?;
    let until = store::first(db, "SELECT until FROM room WHERE key = ?", &of)?;
    let until = until.map_or(Ok(LOG_BYTES), |row| store::as_u64(&row[0]))?;
    if spent > DAY_BYTES || (grows > 0 && size(db)? + grows > until) {
        return Ok(false);
    }
    db.exec("DELETE FROM spent WHERE day != ?", &[store::int(day)])?;
    let args = [of[0].clone(), store::int(day), store::int(spent)];
    let sql = "INSERT OR REPLACE INTO spent(key, day, bytes) VALUES(?, ?, ?)";
    db.exec(sql, &args)?;
    Ok(true)
}

fn size(db: &dyn Sql) -> Result<u64> {
    let row = store::first(db, "SELECT bytes FROM size", &[])?;
    row.map_or(Ok(0), |row| store::as_u64(&row[0]))
}

/// New room for `keys` and no other: a day's, and past what the log holds now. A log that is not
/// full counts as full, or another writer could use the room up first.
pub(crate) fn give(db: &dyn Sql, keys: &[[u8; 32]]) -> Result<()> {
    let until = size(db)?.max(LOG_BYTES) + NEW_ROOM;
    db.exec("DELETE FROM room", &[])?;
    for key in keys {
        let key = store::blob(key);
        db.exec(
            "DELETE FROM spent WHERE key = ?",
            std::slice::from_ref(&key),
        )?;
        let sql = "INSERT INTO room(key, until) VALUES(?, ?)";
        db.exec(sql, &[key, store::int(until)])?;
    }
    Ok(())
}
