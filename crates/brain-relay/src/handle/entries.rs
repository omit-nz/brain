//! The entries of a log and the blobs they name.

use std::collections::HashSet;

use brain_wire::{
    Arrival, Arrivals, Blobs, Entry, MOST_BLOB_BYTES, MOST_BLOBS, Page, Refused, Request, Right,
    TeamKeys, Want, Wire,
};

use super::{Blob, Then, access, blob_key, commit, room, store};
use crate::route::Route;
use crate::sql::{Result, Sql};

/// `POST /entries`: the whole commit is checked, then written in one transaction with its access
/// list. A byte identical resend is accepted. No entry is more than `MOST_ENTRY_BYTES`.
pub fn post_entries(
    db: &dyn Sql,
    now_ms: u64,
    route: &Route,
    req: &Request,
    team: Option<&TeamKeys>,
) -> Result<Then> {
    commit::take(db, now_ms, route, req, team)
}

/// `GET /entries?after={seq}`, a page of entries. A removed key's ends at its last.
pub fn get_entries(db: &dyn Sql, now_ms: u64, route: &Route, req: &Request) -> Result<Then> {
    let (signed, right) = match access::admit(db, now_ms, req)? {
        Ok(admitted) => admitted,
        Err(refused) => return Ok(access::refuse(refused)),
    };
    let until = match right {
        // The kit's holder reads who is in the team before it is released, and no folder.
        Right::Recover if route.log == route.org => i64::MAX as u64,
        Right::Read | Right::Write | Right::Admin => i64::MAX as u64,
        Right::Removed { until_seq, .. } => until_seq,
        Right::Recover => return Ok(access::refuse(Refused::Unlisted)),
    };
    let Some(after) = after(req) else {
        return Ok(access::refuse(Refused::Malformed));
    };
    signed.remember(db, now_ms)?;
    Ok(access::reply(200, &page(db, after, until)?))
}

/// The most arrivals one reply tells, each 24 bytes.
const MOST_ARRIVALS: usize = 10_000;

/// `GET /arrivals?after={seq}`: when each commit that changed the access list came. It says when a
/// computer was let in, which no entry does, by a clock no computer of the team sets.
pub fn get_arrivals(db: &dyn Sql, now_ms: u64, route: &Route, req: &Request) -> Result<Then> {
    let (signed, right) = match access::admit(db, now_ms, req)? {
        Ok(admitted) => admitted,
        Err(refused) => return Ok(access::refuse(refused)),
    };
    if right != Right::Admin && !(right == Right::Recover && route.log == route.org) {
        return Ok(access::refuse(Refused::Unlisted));
    }
    let Some(after) = after(req) else {
        return Ok(access::refuse(Refused::Malformed));
    };
    signed.remember(db, now_ms)?;
    let sql = "SELECT first, last, at_ms FROM arrivals WHERE first > ? ORDER BY first LIMIT ?";
    let args = [store::int(after), store::int(MOST_ARRIVALS as u64 + 1)];
    let mut arrivals = db
        .exec(sql, &args)?
        .iter()
        .map(|row| {
            Ok(Arrival {
                first: store::as_u64(&row[0])?,
                last: store::as_u64(&row[1])?,
                at_ms: store::as_u64(&row[2])?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let more = arrivals.len() > MOST_ARRIVALS;
    arrivals.truncate(MOST_ARRIVALS);
    Ok(access::reply(200, &Arrivals { arrivals, more }))
}

/// The sequence a path asks to go on after.
fn after(req: &Request) -> Option<u64> {
    let (_, after) = req.path.rsplit_once("?after=")?;
    after.parse().ok()
}

/// The entries past `after`, as many as `MOST_BLOB_BYTES` holds and never none. Their sizes are
/// read first, so a page never holds more in memory than it sends.
fn page(db: &dyn Sql, after: u64, until: u64) -> Result<Page> {
    let range = [store::int(after), store::int(until)];
    let sizes = db.exec(
        "SELECT seq, length(bytes) FROM entries WHERE seq > ? AND seq <= ? ORDER BY seq \
         LIMIT 1001",
        &range,
    )?;
    if sizes.is_empty() {
        return Ok(Page {
            entries: Vec::new(),
            more: false,
        });
    }
    let (mut taken, mut bytes, mut last) = (0, 0, after);
    for row in sizes.iter().take(1000) {
        bytes += store::as_u64(&row[1])?;
        if taken > 0 && bytes > MOST_BLOB_BYTES as u64 {
            break;
        }
        taken += 1;
        last = store::as_u64(&row[0])?;
    }
    let rows = db.exec(
        "SELECT bytes FROM entries WHERE seq > ? AND seq <= ? ORDER BY seq",
        &[store::int(after), store::int(last)],
    )?;
    let entries = rows
        .iter()
        .map(|row| store::read::<Entry>(&row[0]))
        .collect::<Result<_>>()?;
    Ok(Page {
        entries,
        more: sizes.len() > taken,
    })
}

/// `POST /b`: at most `MOST_BLOBS` blobs and `MOST_BLOB_BYTES` bytes, Write.
pub fn post_blobs(db: &dyn Sql, now_ms: u64, route: &Route, req: &Request) -> Result<Then> {
    let (signed, right) = match access::admit(db, now_ms, req)? {
        Ok(admitted) => admitted,
        Err(refused) => return Ok(access::refuse(refused)),
    };
    if !matches!(right, Right::Write | Right::Admin) {
        return Ok(access::refuse(Refused::Unlisted));
    }
    // Bounded before it is decoded, which copies every blob.
    if req.body.len() > MOST_BLOB_BYTES + 4 + 4 * MOST_BLOBS {
        return Ok(access::refuse(Refused::TooLarge));
    }
    // The count leads, so too many are refused before one is copied.
    let count = req.body.first_chunk().map(|n| u32::from_be_bytes(*n));
    if count.is_some_and(|n| n as usize > MOST_BLOBS) {
        return Ok(access::refuse(Refused::TooLarge));
    }
    let blobs = match Blobs::from_bytes(&req.body) {
        Ok(Blobs { blobs }) => blobs,
        Err(refused) => return Ok(access::refuse(refused)),
    };
    let bytes: usize = blobs.iter().map(Vec::len).sum();
    if bytes > MOST_BLOB_BYTES {
        return Ok(access::refuse(Refused::TooLarge));
    }
    // Each is a row here, however small.
    let rows = room::ROW_BYTES * blobs.len() as u64;
    if !room::take(db, now_ms, &signed.key, req.body.len() as u64 + rows, rows)? {
        return Ok(access::refuse(Refused::Rate));
    }
    signed.remember(db, now_ms)?;
    let mut sent = HashSet::new();
    let blobs = blobs.into_iter().map(|bytes| Blob::new(route.org, bytes));
    Ok(Then::PutBlobs(
        blobs.filter(|blob| sent.insert(blob.sha256())).collect(),
    ))
}

/// `POST /b/get`: at most `MOST_BLOBS` blobs and `MOST_BLOB_BYTES` bytes, Read, through a log that
/// holds them. The keys are of those held, each once, in the order asked; the shell stops at the
/// byte limit and names as omitted every hash of the `Want` it does not send.
pub fn get_blobs(db: &dyn Sql, now_ms: u64, route: &Route, req: &Request) -> Result<Then> {
    let (signed, right) = match access::admit(db, now_ms, req)? {
        Ok(admitted) => admitted,
        Err(refused) => return Ok(access::refuse(refused)),
    };
    if !matches!(right, Right::Read | Right::Write | Right::Admin) {
        return Ok(access::refuse(Refused::Unlisted));
    }
    if req.body.len() > 4 + 32 * MOST_BLOBS {
        return Ok(access::refuse(Refused::TooLarge));
    }
    let mut hashes = match Want::from_bytes(&req.body) {
        Ok(want) => want.hashes,
        Err(refused) => return Ok(access::refuse(refused)),
    };
    signed.remember(db, now_ms)?;
    // Each is read from R2 once.
    let mut asked = HashSet::new();
    hashes.retain(|hash| asked.insert(*hash));
    let mut keys = Vec::new();
    for hash in hashes {
        let sql = "SELECT 1 FROM blobs WHERE id = ?";
        if store::first(db, sql, &[store::blob(&hash)])?.is_some() {
            keys.push(blob_key(route.org, &hash));
        }
    }
    Ok(Then::GetBlobs(keys))
}
