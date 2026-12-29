//! The message store of joining: a request, the challenge, the reveal, the welcome and the proof
//! of a good `done`, each held sealed. The relay reads none of their contents.

use brain_wire::{
    Challenged, JoinChallenge, JoinDone, JoinHold, JoinOpened, JoinRefuse, JoinRequest, JoinReveal,
    JoinState, JoinWelcome, Joins, Refused, Request, Right, Wire,
};

use crate::handle::Then;
use crate::handle::access::{refuse as refusal, reply, right_of, signed};
use crate::handle::store::{self, as_array, as_u64, blob, int, read};
use crate::route::What;
use crate::sql::{Result, Sql, StoreError, Value};

/// The most requests open at once on a team log.
pub const MOST_OPEN: usize = 5;

/// The most the body of one join step may be, the four bytes of a sealed part's length included.
pub const MESSAGE_CAP: usize = 16384;

/// How long an approver may hold a request open while a second owner is asked.
pub const HOLD_MS: u64 = 86_400_000;

/// How long a request waits for a challenge.
const UNANSWERED_MS: u64 = 1_800_000;

/// How long a challenged request has to finish.
const ANSWERED_MS: u64 = 600_000;

/// How long after it ran out a request is still held.
const KEPT_MS: u64 = 86_400_000;

/// The length of the joiner's one use X-Wing key.
const REPLY_LEN: usize = 1216;

/// A join route: the signature and its nonce, that the team exists, and who the step is open to.
/// The nonce is remembered only for a step that was taken.
pub(crate) fn serve(db: &dyn Sql, now_ms: u64, what: What, req: &Request) -> Result<Then> {
    let signed = match signed(db, now_ms, req)? {
        Ok(signed) => signed,
        Err(refused) => return Ok(refusal(refused)),
    };
    if store::state(db)?.is_none() {
        return Ok(refusal(Refused::Unlisted));
    }
    let admin = matches!(
        what,
        What::GetJoinList
            | What::PostChallenge(_)
            | What::PostWelcome(_)
            | What::PostRefuse(_)
            | What::HoldJoin(_)
    );
    if admin && right_of(db, now_ms, &signed.key)? != Some(Right::Admin) {
        return Ok(refusal(Refused::Unlisted));
    }
    if req.body.len() > MESSAGE_CAP {
        return Ok(refusal(Refused::TooLarge));
    }
    if matches!(what, What::GetJoinList | What::GetJoin(_)) && !req.body.is_empty() {
        return Ok(refusal(Refused::Malformed));
    }
    // A joiner makes a new seed for every join, so a key the log lists never opens one.
    if what == What::PostJoin && store::listed(db, &signed.key)?.is_some() {
        return Ok(refusal(Refused::Unlisted));
    }
    let then = step(db, now_ms, signed.key, what, &req.body)?;
    if matches!(&then, Then::Reply(reply) if reply.status == 200) {
        signed.remember(db, now_ms)?;
        let old = int(now_ms.saturating_sub(KEPT_MS));
        db.exec("DELETE FROM joins WHERE expires_ms <= ?", &[old])?;
    }
    Ok(then)
}

/// Decodes the step's body and takes it.
fn step(db: &dyn Sql, now_ms: u64, signer: [u8; 32], what: What, body: &[u8]) -> Result<Then> {
    macro_rules! decoded {
        ($type:ty) => {
            match <$type>::from_bytes(body) {
                Ok(value) => value,
                Err(refused) => return Ok(refusal(refused)),
            }
        };
    }
    match what {
        What::PostJoin => open(db, now_ms, signer, &decoded!(JoinRequest)),
        What::GetJoinList => list(db, now_ms),
        What::GetJoin(n) => state(db, now_ms, signer, n),
        What::PostChallenge(n) => challenge(db, now_ms, signer, n, &decoded!(JoinChallenge)),
        What::PostReveal(n) => reveal(db, now_ms, signer, n, &decoded!(JoinReveal)),
        What::PostWelcome(n) => welcome(db, now_ms, signer, n, &decoded!(JoinWelcome)),
        What::PostDone(n) => done(db, now_ms, signer, n, &decoded!(JoinDone)),
        What::PostRefuse(n) => refuse(db, now_ms, signer, n, decoded!(JoinRefuse)),
        What::HoldJoin(n) => hold(db, now_ms, signer, n, decoded!(JoinHold)),
        _ => Ok(refusal(Refused::NotFound)),
    }
}

/// An empty reply to a step that was taken.
fn taken() -> Then {
    reply(200, &JoinHold)
}

const COLUMNS: &str = "n, key, request, opened_ms, expires_ms, refused, challenged, reveal, \
                       welcome, done";

fn held<T: Wire>(value: &Value) -> Result<Option<T>> {
    match value {
        Value::Null => Ok(None),
        value => read(value).map(Some),
    }
}

fn from_row(row: &[Value]) -> Result<JoinState> {
    Ok(JoinState {
        n: as_u64(&row[0])?,
        key: as_array(&row[1])?,
        request: read(&row[2])?,
        opened_ms: as_u64(&row[3])?,
        expires_ms: as_u64(&row[4])?,
        refused: as_u64(&row[5])? != 0,
        challenged: held(&row[6])?,
        reveal: held(&row[7])?,
        welcome: held(&row[8])?,
        done: held(&row[9])?,
    })
}

fn find(db: &dyn Sql, n: u64) -> Result<Option<JoinState>> {
    let sql = format!("SELECT {COLUMNS} FROM joins WHERE n = ?");
    // A number past what a row can hold names none.
    if n > store::MOST_INTEGER {
        return Ok(None);
    }
    store::first(db, &sql, &[int(n)])?
        .map(|row| from_row(&row))
        .transpose()
}

/// The request a step moves, or why it does not: it must still be open.
fn live(found: Option<JoinState>, now_ms: u64) -> std::result::Result<JoinState, Refused> {
    let state = found.ok_or(Refused::NotFound)?;
    if state.refused || now_ms >= state.expires_ms {
        return Err(Refused::Gone);
    }
    Ok(state)
}

/// The live request `n`, refused to an Admin other than the one that challenged it.
fn challenged_by(
    found: Option<JoinState>,
    now_ms: u64,
    signer: [u8; 32],
) -> std::result::Result<JoinState, Refused> {
    let state = live(found, now_ms)?;
    match &state.challenged {
        Some(challenged) if challenged.by != signer => Err(Refused::Unlisted),
        _ => Ok(state),
    }
}

/// The live request `n` for the key that opened it. Another's and one never made read alike.
fn own(
    db: &dyn Sql,
    now_ms: u64,
    signer: [u8; 32],
    n: u64,
) -> Result<std::result::Result<JoinState, Refused>> {
    let found = find(db, n)?.filter(|state| state.key == signer);
    Ok(match found {
        None => Err(Refused::Unlisted),
        found => live(found, now_ms),
    })
}

/// Writes one message of request `n`.
fn keep(db: &dyn Sql, column: &'static str, n: u64, message: &dyn Fn() -> Vec<u8>) -> Result<Then> {
    let sql = format!("UPDATE joins SET {column} = ? WHERE n = ?");
    db.exec(&sql, &[blob(&message()), int(n)])?;
    Ok(taken())
}

fn expire_at(db: &dyn Sql, n: u64, at_ms: u64) -> Result<()> {
    let sql = "UPDATE joins SET expires_ms = ? WHERE n = ?";
    db.exec(sql, &[int(at_ms), int(n)])?;
    Ok(())
}

/// `POST /join`: a ticket and a signature by the joiner's key open request `n`.
pub fn open(db: &dyn Sql, now_ms: u64, signer: [u8; 32], request: &JoinRequest) -> Result<Then> {
    if request.reply.len() != REPLY_LEN {
        return Ok(refusal(Refused::Malformed));
    }
    let sql = "SELECT count(*) FROM joins WHERE refused = 0 AND done IS NULL AND expires_ms > ?";
    let open = store::first(db, sql, &[int(now_ms)])?;
    let open = open.map_or(Ok(0), |row| as_u64(&row[0]))?;
    if open >= MOST_OPEN as u64 {
        return Ok(refusal(Refused::Rate));
    }
    let args = [
        blob(&signer),
        blob(&request.to_bytes()),
        int(now_ms),
        int(now_ms.saturating_add(UNANSWERED_MS)),
    ];
    let sql = "INSERT INTO joins(key, request, opened_ms, expires_ms, refused) \
               VALUES(?, ?, ?, ?, 0) RETURNING n";
    let row = db.exec(sql, &args)?;
    let none = || StoreError("a join was not given a number".into());
    let n = as_u64(&row.first().ok_or_else(none)?[0])?;
    Ok(reply(200, &JoinOpened { n }))
}

/// `GET /join/{n}`, only to the key that opened request `n`. A refused request and one whose
/// joiner has said `done` are told as they are for as long as they are held, so the joiner can say
/// so or finish; any other that ran out is gone.
pub fn state(db: &dyn Sql, now_ms: u64, signer: [u8; 32], n: u64) -> Result<Then> {
    let found = find(db, n)?.filter(|state| state.key == signer);
    Ok(match found {
        None => refusal(Refused::Unlisted),
        Some(state) if !state.refused && state.done.is_none() && now_ms >= state.expires_ms => {
            refusal(Refused::Gone)
        }
        Some(state) => reply(200, &state),
    })
}

/// The requests an Admin reads: those still open, and those whose joiner has said `done`, which
/// is how the approver reads it.
pub fn list(db: &dyn Sql, now_ms: u64) -> Result<Then> {
    let sql = format!(
        "SELECT {COLUMNS} FROM joins WHERE refused = 0 AND (expires_ms > ? OR done IS NOT NULL) \
         AND expires_ms > ? ORDER BY n"
    );
    let args = [int(now_ms), int(now_ms.saturating_sub(KEPT_MS))];
    let open = db
        .exec(&sql, &args)?
        .iter()
        .map(|row| from_row(row))
        .collect::<Result<_>>()?;
    Ok(reply(200, &Joins { open }))
}

/// An Admin's challenge; the relay records the challenger's key.
pub fn challenge(
    db: &dyn Sql,
    now_ms: u64,
    signer: [u8; 32],
    n: u64,
    challenge: &JoinChallenge,
) -> Result<Then> {
    let state = match live(find(db, n)?, now_ms) {
        Ok(state) => state,
        Err(refused) => return Ok(refusal(refused)),
    };
    if state.challenged.is_some() {
        return Ok(refusal(Refused::Conflict));
    }
    expire_at(db, n, now_ms.saturating_add(ANSWERED_MS))?;
    keep(db, "challenged", n, &|| {
        Challenged {
            by: signer,
            at_ms: now_ms,
            challenge: challenge.clone(),
        }
        .to_bytes()
    })
}

/// The joiner's reveal, only from the key that opened the request.
pub fn reveal(
    db: &dyn Sql,
    now_ms: u64,
    signer: [u8; 32],
    n: u64,
    reveal: &JoinReveal,
) -> Result<Then> {
    let state = match own(db, now_ms, signer, n)? {
        Ok(state) => state,
        Err(refused) => return Ok(refusal(refused)),
    };
    if state.challenged.is_none() || state.reveal.is_some() {
        return Ok(refusal(Refused::Conflict));
    }
    keep(db, "reveal", n, &|| reveal.to_bytes())
}

/// The welcome, from the Admin that challenged: the reveal is sealed to its reply key, so no
/// other can make one the joiner takes. It leaves the joiner time to type the finish code.
pub fn welcome(
    db: &dyn Sql,
    now_ms: u64,
    signer: [u8; 32],
    n: u64,
    welcome: &JoinWelcome,
) -> Result<Then> {
    let state = match challenged_by(find(db, n)?, now_ms, signer) {
        Ok(state) => state,
        Err(refused) => return Ok(refusal(refused)),
    };
    if state.reveal.is_none() || state.welcome.is_some() {
        return Ok(refusal(Refused::Conflict));
    }
    expire_at(
        db,
        n,
        state.expires_ms.max(now_ms.saturating_add(ANSWERED_MS)),
    )?;
    keep(db, "welcome", n, &|| welcome.to_bytes())
}

/// The joiner's `done`, only from the key that opened the request.
pub fn done(db: &dyn Sql, now_ms: u64, signer: [u8; 32], n: u64, done: &JoinDone) -> Result<Then> {
    let state = match own(db, now_ms, signer, n)? {
        Ok(state) => state,
        Err(refused) => return Ok(refusal(refused)),
    };
    if state.welcome.is_none() || state.done.is_some() {
        return Ok(refusal(Refused::Conflict));
    }
    keep(db, "done", n, &|| done.to_bytes())
}

/// An Admin ending a request. One whose joiner has said `done` is finished: refusing it would
/// hide the `done` from the approver.
pub fn refuse(
    db: &dyn Sql,
    now_ms: u64,
    signer: [u8; 32],
    n: u64,
    refuse: JoinRefuse,
) -> Result<Then> {
    let _ = (signer, refuse);
    let state = match live(find(db, n)?, now_ms) {
        Ok(state) => state,
        Err(refused) => return Ok(refusal(refused)),
    };
    if state.done.is_some() {
        return Ok(refusal(Refused::Conflict));
    }
    db.exec("UPDATE joins SET refused = 1 WHERE n = ?", &[int(n)])?;
    Ok(taken())
}

/// `POST /join/{n}/hold`, from the Admin that challenged, once the joiner has revealed: keeps the
/// request open until `HOLD_MS` after the challenge, however often it is asked.
pub fn hold(db: &dyn Sql, now_ms: u64, signer: [u8; 32], n: u64, hold: JoinHold) -> Result<Then> {
    let _ = hold;
    let state = match challenged_by(find(db, n)?, now_ms, signer) {
        Ok(state) => state,
        Err(refused) => return Ok(refusal(refused)),
    };
    let (Some(challenged), Some(_), None) = (state.challenged, state.reveal, state.welcome) else {
        return Ok(refusal(Refused::Conflict));
    };
    expire_at(db, n, challenged.at_ms.saturating_add(HOLD_MS))?;
    Ok(taken())
}
