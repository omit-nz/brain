//! The approval exchange: a new computer commits, a member challenges, the new computer reveals,
//! and after it is added it says whether it finished. The relay keeps each message (at most
//! 4 KiB) and the order; it checks nothing in them, since only the two people's typed codes can.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use serde_json::{Value, json};

use crate::sql::{blob, int, opt_blob, opt_int};
use crate::{Access, Ctx, Param, Response, Stop, Who, hex, ok, stop};

const MESSAGE: usize = 4096;
const OPEN: usize = 5;
const UNANSWERED_MS: u64 = 1_800_000;
const ANSWERED_MS: u64 = 600_000;
const KEPT_MS: u64 = 24 * 3600 * 1000;

struct Row {
    n: i64,
    computer: Vec<u8>,
    commitment: Vec<u8>,
    committed_at: u64,
    challenge: Option<Vec<u8>>,
    challenged_at: Option<u64>,
    reveal: Option<Vec<u8>>,
    done: Option<Vec<u8>>,
    refused: bool,
}

impl Row {
    fn expired(&self, ms: u64) -> bool {
        match self.challenged_at {
            Some(at) => ms > at + ANSWERED_MS,
            None => ms > self.committed_at + UNANSWERED_MS,
        }
    }

    fn open(&self, ms: u64) -> bool {
        !self.refused && self.done.is_none() && !self.expired(ms)
    }

    fn json(&self, ms: u64) -> Value {
        let b = |v: &Option<Vec<u8>>| v.as_ref().map(|v| B64.encode(v));
        json!({
            "n": self.n,
            "computer": hex(&self.computer),
            "commitment": B64.encode(&self.commitment),
            "committed_at": self.committed_at,
            "challenge": b(&self.challenge),
            "challenged_at": self.challenged_at,
            "reveal": b(&self.reveal),
            "done": b(&self.done),
            "refused": self.refused,
            "expired": self.expired(ms),
        })
    }
}

fn rows(cx: &Ctx<'_>, only: Option<i64>) -> Result<Vec<Row>, Stop> {
    let (filter, params) = match only {
        Some(n) => (" WHERE n = ?1", vec![Param::Int(n)]),
        None => ("", vec![]),
    };
    let found = cx.db.run(
        &format!(
            "SELECT n, computer, commitment, committed_at, challenge, challenged_at, reveal, done,
                    refused FROM joins{filter} ORDER BY n"
        ),
        &params,
    )?;
    Ok(found
        .iter()
        .map(|r| Row {
            n: int(&r[0]),
            computer: blob(&r[1]).to_vec(),
            commitment: blob(&r[2]).to_vec(),
            committed_at: int(&r[3]) as u64,
            challenge: opt_blob(&r[4]).map(<[u8]>::to_vec),
            challenged_at: opt_int(&r[5]).map(|v| v as u64),
            reveal: opt_blob(&r[6]).map(<[u8]>::to_vec),
            done: opt_blob(&r[7]).map(<[u8]>::to_vec),
            refused: int(&r[8]) != 0,
        })
        .collect())
}

fn one(cx: &Ctx<'_>, n: i64) -> Result<Row, Stop> {
    rows(cx, Some(n))?
        .pop()
        .ok_or_else(|| stop(404, "no-such-join"))
}

fn message(cx: &Ctx<'_>) -> Result<Vec<u8>, Stop> {
    let body = cx.req.body;
    if body.is_empty() || body.len() > MESSAGE {
        return Err(stop(400, "bad-message"));
    }
    Ok(body.to_vec())
}

/// A request that can still move: not refused, not run out.
fn live(row: &Row, cx: &Ctx<'_>) -> Result<(), Stop> {
    if row.refused {
        return Err(stop(410, "refused"));
    }
    if row.expired(cx.ms) {
        return Err(stop(410, "expired"));
    }
    Ok(())
}

pub(crate) fn post(cx: &Ctx<'_>, who: &Who) -> Result<Response, Stop> {
    let commitment = message(cx)?;
    cx.db.run(
        "DELETE FROM joins WHERE committed_at < ?1",
        &[Param::Int(cx.ms.saturating_sub(KEPT_MS) as i64)],
    )?;
    if rows(cx, None)?.iter().filter(|r| r.open(cx.ms)).count() >= OPEN {
        return Err(stop(429, "too-many-joins"));
    }
    let made = cx.db.run(
        "INSERT INTO joins(computer, commitment, committed_at) VALUES (?1, ?2, ?3) RETURNING n",
        &[
            Param::Blob(who.computer.0.to_vec()),
            Param::Blob(commitment),
            Param::Int(cx.ms as i64),
        ],
    )?;
    Ok(ok(json!({"n": int(&made[0][0])})))
}

pub(crate) fn list(cx: &Ctx<'_>) -> Result<Response, Stop> {
    let open: Vec<Value> = rows(cx, None)?
        .iter()
        .filter(|r| r.open(cx.ms))
        .map(|r| r.json(cx.ms))
        .collect();
    Ok(ok(json!({"joins": open})))
}

pub(crate) fn get(cx: &Ctx<'_>, who: &Who, access: Access, n: i64) -> Result<Response, Stop> {
    let row = one(cx, n)?;
    if access == Access::Joiner && row.computer != who.computer.0 {
        return Err(stop(403, "not-yours"));
    }
    Ok(ok(row.json(cx.ms)))
}

pub(crate) fn challenge(cx: &Ctx<'_>, n: i64) -> Result<Response, Stop> {
    let row = one(cx, n)?;
    live(&row, cx)?;
    if row.challenge.is_some() {
        return Err(stop(409, "already-challenged"));
    }
    let body = message(cx)?;
    cx.db.run(
        "UPDATE joins SET challenge = ?2, challenged_at = ?3 WHERE n = ?1",
        &[Param::Int(n), Param::Blob(body), Param::Int(cx.ms as i64)],
    )?;
    Ok(ok(json!({})))
}

pub(crate) fn reveal(cx: &Ctx<'_>, who: &Who, n: i64) -> Result<Response, Stop> {
    let row = one(cx, n)?;
    if row.computer != who.computer.0 {
        return Err(stop(403, "not-yours"));
    }
    live(&row, cx)?;
    if row.challenge.is_none() {
        return Err(stop(409, "no-challenge"));
    }
    if row.reveal.is_some() {
        return Err(stop(409, "already-revealed"));
    }
    let body = message(cx)?;
    cx.db.run(
        "UPDATE joins SET reveal = ?2 WHERE n = ?1",
        &[Param::Int(n), Param::Blob(body)],
    )?;
    Ok(ok(json!({})))
}

/// Said by the added computer once it has typed its code, or found it could not. It may come
/// after the request has run out, since the approver reads it after adding.
pub(crate) fn done(cx: &Ctx<'_>, who: &Who, n: i64) -> Result<Response, Stop> {
    let row = one(cx, n)?;
    if row.computer != who.computer.0 {
        return Err(stop(403, "not-yours"));
    }
    if row.refused {
        return Err(stop(410, "refused"));
    }
    if row.reveal.is_none() {
        return Err(stop(409, "no-reveal"));
    }
    if row.done.is_some() {
        return Err(stop(409, "already-done"));
    }
    let body = message(cx)?;
    cx.db.run(
        "UPDATE joins SET done = ?2 WHERE n = ?1",
        &[Param::Int(n), Param::Blob(body)],
    )?;
    Ok(ok(json!({})))
}

/// A member refuses a request, which stays refused and cannot be opened again.
pub(crate) fn refuse(cx: &Ctx<'_>, n: i64) -> Result<Response, Stop> {
    one(cx, n)?;
    cx.db.run(
        "UPDATE joins SET refused = 1 WHERE n = ?1",
        &[Param::Int(n)],
    )?;
    Ok(ok(json!({})))
}
