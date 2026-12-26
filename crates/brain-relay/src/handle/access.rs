//! Who may do what in a log, and the team object's side of the socket.

use brain_wire::{
    AccessState, FRESH_MS, Head, Id, Listed, Prove, Refused, Request, Response, Right, Wire,
    verify_request,
};

use super::store::Hashes;
use super::{Then, cut, store};
use crate::route::Route;
use crate::sql::{Result, Sql, Value};

/// Whether a list entry still counts: at `not_after` it has ended.
pub(crate) fn live(listed: &Listed, now_ms: u64) -> bool {
    listed.not_after.is_none_or(|end| now_ms < end)
}

/// What `key` may do in this log now, or none when it is not listed or has expired.
pub(crate) fn right_of(db: &dyn Sql, now_ms: u64, key: &[u8; 32]) -> Result<Option<Right>> {
    let listed = store::listed(db, key)?;
    if listed.as_ref().is_some_and(|listed| !live(listed, now_ms)) {
        return Ok(None);
    }
    let listed = listed.map(|listed| listed.right);
    cut::after_cut(db, key, listed, &mut Hashes::default())
}

/// A request whose signature holds and whose nonce is new.
pub(crate) struct Signed {
    pub key: [u8; 32],
    nonce: [u8; 16],
}

impl Signed {
    /// Refuses the same request from here on. Kept for twice the freshness window.
    pub(crate) fn remember(&self, db: &dyn Sql, now_ms: u64) -> Result<()> {
        store::ensure(db)?;
        let oldest = now_ms.saturating_sub(2 * FRESH_MS);
        // Few are held at once, and an index on `at` would cost a row written a request.
        db.exec("DELETE FROM nonces WHERE at < ?", &[store::int(oldest)])?;
        let args = [store::blob(&self.nonce), store::int(now_ms)];
        db.exec("INSERT INTO nonces(nonce, at) VALUES(?, ?)", &args)?;
        Ok(())
    }
}

/// Checks the request's signature, before storage is touched, that it is for the log this object
/// holds, so that nothing is written over another's, and its nonce. The inner `Err` is the refusal
/// to reply.
pub(crate) fn signed(
    db: &dyn Sql,
    now_ms: u64,
    req: &Request,
) -> Result<std::result::Result<Signed, Refused>> {
    let (key, nonce) = match verify_request(req, now_ms) {
        Ok(signed) => signed,
        Err(refused) => return Ok(Err(refused)),
    };
    let route = match crate::route::route(req) {
        Ok(route) => route,
        Err(refused) => return Ok(Err(refused)),
    };
    if store::ids(db)?.is_some_and(|held| held != (route.org, route.log)) {
        return Ok(Err(Refused::NotFound));
    }
    let sql = "SELECT 1 FROM nonces WHERE nonce = ? AND at >= ?";
    let oldest = now_ms.saturating_sub(2 * FRESH_MS);
    let args = [store::blob(&nonce), store::int(oldest)];
    let seen = store::made(db)? && store::first(db, sql, &args)?.is_some();
    Ok(match seen {
        true => Err(Refused::Replayed),
        false => Ok(Signed { key, nonce }),
    })
}

/// A signed request by a key this log lists, and what that key may do.
pub(crate) fn admit(
    db: &dyn Sql,
    now_ms: u64,
    req: &Request,
) -> Result<std::result::Result<(Signed, Right), Refused>> {
    let signed = match signed(db, now_ms, req)? {
        Ok(signed) => signed,
        Err(refused) => return Ok(Err(refused)),
    };
    let right = right_of(db, now_ms, &signed.key)?;
    Ok(right.map(|right| (signed, right)).ok_or(Refused::Unlisted))
}

/// `GET /socket`: any listed key, a removed or recovery one included, since the socket is how it
/// learns of that. What it is told waits for its proof.
pub(crate) fn open_socket(db: &dyn Sql, now_ms: u64, req: &Request) -> Result<Then> {
    Ok(match admit(db, now_ms, req)? {
        Ok((signed, _)) => {
            signed.remember(db, now_ms)?;
            Then::Socket
        }
        Err(refused) => refuse(refused),
    })
}

/// The reply that says why something was not taken.
pub(crate) fn refuse(refused: Refused) -> Then {
    reply(refused.status(), &refused.code())
}

pub(crate) fn reply<T: Wire>(status: u16, body: &T) -> Then {
    let body = body.to_bytes();
    Then::Reply(Response { status, body })
}

/// `GET /access`, Admin: the list as it stands.
pub fn get_access(db: &dyn Sql, now_ms: u64, route: &Route, req: &Request) -> Result<Then> {
    let _ = route;
    let (signed, right) = match admit(db, now_ms, req)? {
        Ok(admitted) => admitted,
        Err(refused) => return Ok(refuse(refused)),
    };
    let state = store::state(db)?.filter(|_| right == Right::Admin);
    let Some(state) = state else {
        return Ok(refuse(Refused::Unlisted));
    };
    signed.remember(db, now_ms)?;
    let keys = store::access_list(db)?;
    let state = AccessState {
        version: state.version,
        epoch: state.epoch,
        keys,
    };
    Ok(reply(200, &state))
}

/// Whether `key` is Admin on this log now. The shell asks the team object before a folder log's
/// first commit.
pub fn is_admin(db: &dyn Sql, now_ms: u64, key: &[u8; 32]) -> Result<bool> {
    Ok(right_of(db, now_ms, key)? == Some(Right::Admin))
}

/// The key a socket proved, or none when the signature is not over this challenge.
pub fn prove(challenge: [u8; 32], proof: &Prove) -> Option<[u8; 32]> {
    proof.verify(challenge).ok().map(|()| proof.key)
}

/// Whether a right on the team log makes its key a computer of the team. A recovery key and a
/// removed one are listed there and are none.
pub(crate) fn is_member(right: Option<&Right>) -> bool {
    matches!(right, Some(Right::Read | Right::Write | Right::Admin))
}

/// The logs that list a proven key and where each one's head is: all the socket is told. Asked of
/// the team object. A member is told of every log that lists it, and so is a key the team log never
/// listed, whom a folder let in by itself. Any other is told of the logs that list it to recover,
/// while the team does too, or of the team log's head up to its removal. One removed from a folder
/// is told that folder's head up to there.
pub fn visible(db: &dyn Sql, now_ms: u64, proven: [u8; 32]) -> Result<Vec<(Id, Head)>> {
    let Some((_, team)) = store::ids(db)? else {
        return Ok(Vec::new());
    };
    let right = right_of(db, now_ms, &proven)?;
    let of_no_team = store::listed(db, &proven)?.is_none() && !cut::holds(db, &proven)?;
    let everywhere = of_no_team || is_member(right.as_ref());
    match right {
        Some(Right::Removed { until_seq, hash }) => {
            let head = Head {
                seq: until_seq,
                hash,
            };
            return Ok(vec![(team, head)]);
        }
        None if !of_no_team => return Ok(Vec::new()),
        _ => {}
    }
    let sql = "SELECT readers.log, readers.rights, readers.not_after, seen.head_seq, \
               seen.head_hash FROM readers JOIN seen ON seen.log = readers.log \
               WHERE readers.key = ? ORDER BY readers.log";
    let mut heads = Vec::new();
    for row in db.exec(sql, &[store::blob(&proven)])? {
        let ended = match &row[2] {
            Value::Null => false,
            end => now_ms >= store::as_u64(end)?,
        };
        let right = store::read(&row[1])?;
        if ended || (!everywhere && right != Right::Recover) {
            continue;
        }
        let mut head = Head {
            seq: store::as_u64(&row[3])?,
            hash: store::as_array(&row[4])?,
        };
        if let Right::Removed { until_seq, hash } = right
            && until_seq < head.seq
        {
            head = Head {
                seq: until_seq,
                hash,
            };
        }
        heads.push((store::as_id(&row[0])?, head));
    }
    Ok(heads)
}
