//! The recovery of a team whose owner computers are lost or taken: the kit starts one, everyone is
//! told, and after the delay the kit alone may post one `/owners` that lets a new computer in. The
//! delay is relay policy: secrecy rests on the kit itself.

use brain_wire::{RecoveryAct, RecoveryState, Refused, Request, Right, Wire};

use crate::handle::access::{admit, refuse, reply};
use crate::handle::{Then, owners, store};
use crate::route::{Route, What};
use crate::sql::{Result, Sql};

/// A release is taken no sooner than this after a start, on the relay's clock: 72 hours.
pub const DELAY_MS: u64 = 259_200_000;

/// `POST /recovery` by the kit, and `GET /recovery` by any computer of the team. The team log
/// alone has one, so that every start is announced: the shell sends the state it replies with to
/// each socket of the team as a `ServerMsg::Recovery`.
pub(crate) fn serve(db: &dyn Sql, now_ms: u64, route: &Route, req: &Request) -> Result<Then> {
    let (signed, right) = match admit(db, now_ms, req)? {
        Ok(admitted) => admitted,
        Err(refused) => return Ok(refuse(refused)),
    };
    let starts = route.what == What::PostRecovery;
    let may = match right {
        Right::Recover => true,
        Right::Read | Right::Write | Right::Admin => !starts,
        Right::Removed { .. } => false,
    };
    if route.log != route.org || !may {
        return Ok(refuse(Refused::Unlisted));
    }
    if starts {
        match RecoveryAct::from_bytes(&req.body) {
            Ok(RecoveryAct::Started) => start(db, now_ms)?,
            Err(refused) => return Ok(refuse(refused)),
        }
    }
    signed.remember(db, now_ms)?;
    Ok(reply(200, &state(db)?))
}

/// A recovery that waits already goes on from when it was first started.
fn start(db: &dyn Sql, now_ms: u64) -> Result<()> {
    store::ensure(db)?;
    let sql = "INSERT OR IGNORE INTO recovery(one, started) VALUES(1, ?)";
    db.exec(sql, &[store::int(now_ms)])?;
    Ok(())
}

/// Ends the recovery that waits, if one does.
pub(crate) fn end(db: &dyn Sql) -> Result<()> {
    db.exec("DELETE FROM recovery", &[])?;
    Ok(())
}

/// Whether a recovery waits and when its release is first taken.
pub fn state(db: &dyn Sql) -> Result<RecoveryState> {
    Ok(RecoveryState {
        release_ms: release_ms(db)?,
        number: owners::number(db)?,
    })
}

fn release_ms(db: &dyn Sql) -> Result<Option<u64>> {
    if !store::made(db)? {
        return Ok(None);
    }
    let row = store::first(db, "SELECT started FROM recovery", &[])?;
    let started = row.map(|row| store::as_u64(&row[0])).transpose()?;
    Ok(started.map(|started| started.saturating_add(DELAY_MS)))
}

/// Whether the delay has passed, so the recovery key alone may post one `/owners`.
pub fn released(db: &dyn Sql, now_ms: u64) -> Result<bool> {
    Ok(release_ms(db)?.is_some_and(|release| now_ms >= release))
}
