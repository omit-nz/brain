//! omit's relay: it checks signed entries, numbers them in the order received and gives a
//! computer everything after the number it last saw. It links no cipher, so it cannot read a note.
//! The rules are plain SQL behind `Sql`, tested on SQLite; the Worker shell runs them on a
//! Durable Object, one per workspace.
//!
//! An error's body is its code word, then (when there is more) a newline and the rest: for
//! `author-head`, that author's head entry as the relay holds it; for `over-limit`, the limit's
//! name (`bytes`, `computers` or `request`).
//!
//! The wire: headers `brain-ticket`, `brain-auth` (and `brain-recovery` with a recovery proof);
//! `PUT /v1/w/{id}` takes the genesis entry's bytes; `POST .../entries` takes
//! `{"entries": [base64url of each entry]}`; `GET .../entries?after=N` gives
//! `{"more", "release", "entries": [{"receipt", "received_at", "entry"}]}`; the join routes
//! give and take messages of at most 4 KiB, base64url in the JSON a row is shown as.

use std::collections::HashMap;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use brain_log::{
    Entry, Key, MEMBERSHIP, Members, Membership, Op, Refused, Ticket, WorkspaceId, clock_ahead,
    request, ticket,
};
use ed25519_dalek::VerifyingKey;
use serde_json::{Value, json};

mod join;
#[cfg(target_arch = "wasm32")]
mod shell;
mod sql;

pub use sql::{Param, Sql};
use sql::{SCHEMA, blob, int};

pub struct Request<'a> {
    pub method: &'a str,
    pub path_and_query: &'a str,
    pub ticket: &'a str,
    pub auth: &'a str,
    pub recovery: Option<&'a str>,
    pub body: &'a [u8],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

/// A request body over this is refused before anything is read.
const MAX_REQUEST: usize = 8 << 20;
/// A stored entry is cut into rows of this size, since a Durable Object's rows are capped.
const PART: usize = 1 << 20;
/// A page of entries holds at most this many bytes, except that it always holds one entry.
const PAGE: usize = 4 << 20;
const RELEASE_MS: u64 = 7 * 24 * 3600 * 1000;

pub(crate) struct Stop(pub Response);

impl From<anyhow::Error> for Stop {
    fn from(_: anyhow::Error) -> Stop {
        stop(500, "storage")
    }
}

pub(crate) fn stop(status: u16, code: &str) -> Stop {
    Stop(Response {
        status,
        body: code.as_bytes().to_vec(),
    })
}

fn stop_with(status: u16, code: &str, rest: &[u8]) -> Stop {
    let mut body = code.as_bytes().to_vec();
    body.push(b'\n');
    body.extend_from_slice(rest);
    Stop(Response { status, body })
}

pub(crate) fn ok(v: Value) -> Response {
    Response {
        status: 200,
        body: serde_json::to_vec(&v).expect("json serialises"),
    }
}

fn refused(r: Refused) -> Stop {
    match r {
        Refused::NotMember => stop(403, "not-member"),
        Refused::Removed => stop(401, "removed"),
        Refused::StaleEpoch => stop(412, "stale-epoch"),
        Refused::BadSignature => stop(401, "bad-signature"),
        Refused::StaleRequest => stop(401, "stale-request"),
        Refused::BadChain => stop(400, "bad-chain"),
        Refused::ClockAhead => stop(422, "clock-ahead"),
        Refused::MembershipHead => stop(409, "membership-head"),
        Refused::StaleRemoval => stop(409, "author-head"),
        Refused::TicketExpired => stop(401, "ticket-expired"),
        Refused::BadTicket => stop(401, "bad-ticket"),
    }
}

pub(crate) fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub(crate) fn unhex<const N: usize>(s: &str) -> Option<[u8; N]> {
    if s.len() != 2 * N || !s.is_ascii() {
        return None;
    }
    let mut out = [0u8; N];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

enum Route {
    Create,
    Delete,
    PostEntries,
    GetEntries(i64),
    JoinPost,
    JoinList,
    JoinGet(i64),
    JoinChallenge(i64),
    JoinReveal(i64),
    JoinDone(i64),
    JoinRefuse(i64),
    Revoke(Key),
    ReleaseSet,
    ReleaseCancel,
    State,
}

fn parse(req: &Request<'_>) -> Result<(WorkspaceId, Route), Stop> {
    let (path, query) = req
        .path_and_query
        .split_once('?')
        .unwrap_or((req.path_and_query, ""));
    let parts: Vec<&str> = path.split('/').collect();
    let not_found = || stop(404, "not-found");
    let ["", "v1", "w", id, rest @ ..] = parts.as_slice() else {
        return Err(not_found());
    };
    let id = WorkspaceId(unhex::<16>(id).ok_or_else(not_found)?);
    let n = |s: &str| s.parse::<i64>().map_err(|_| not_found());
    let after = || {
        query
            .split('&')
            .find_map(|kv| kv.strip_prefix("after="))
            .map_or(Ok(0), |v| {
                v.parse::<i64>().map_err(|_| stop(400, "bad-query"))
            })
    };
    let route = match (req.method, rest) {
        ("PUT", []) => Route::Create,
        ("DELETE", []) => Route::Delete,
        ("POST", ["entries"]) => Route::PostEntries,
        ("GET", ["entries"]) => Route::GetEntries(after()?),
        ("POST", ["join"]) => Route::JoinPost,
        ("GET", ["join"]) => Route::JoinList,
        ("GET", ["join", k]) => Route::JoinGet(n(k)?),
        ("DELETE", ["join", k]) => Route::JoinRefuse(n(k)?),
        ("POST", ["join", k, "challenge"]) => Route::JoinChallenge(n(k)?),
        ("POST", ["join", k, "reveal"]) => Route::JoinReveal(n(k)?),
        ("POST", ["join", k, "done"]) => Route::JoinDone(n(k)?),
        ("POST", ["revoke", c]) => Route::Revoke(Key(unhex::<32>(c).ok_or_else(not_found)?)),
        ("POST", ["release"]) => Route::ReleaseSet,
        ("DELETE", ["release"]) => Route::ReleaseCancel,
        ("GET", ["state"]) => Route::State,
        _ => return Err(not_found()),
    };
    Ok((id, route))
}

pub(crate) struct Ctx<'a> {
    pub db: &'a dyn Sql,
    pub req: &'a Request<'a>,
    pub id: WorkspaceId,
    pub ms: u64,
    trusted: &'a VerifyingKey,
}

impl Ctx<'_> {
    fn admin(&self) -> Result<(), Stop> {
        request::verify_admin(
            self.req.auth,
            self.req.method,
            self.req.path_and_query,
            self.req.body,
            self.ms,
            self.trusted,
        )
        .map_err(refused)
    }
}

pub(crate) struct Who {
    pub computer: Key,
    pub ticket: Ticket,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Access {
    Recovery,
    Member,
    Joiner,
}

impl Access {
    pub(crate) fn member(self) -> Result<(), Stop> {
        if self == Access::Joiner {
            Err(stop(403, "not-member"))
        } else {
            Ok(())
        }
    }
}

#[derive(Default)]
struct Meta {
    workspace: Option<String>,
    deleted: bool,
    release: Option<u64>,
}

fn meta(db: &dyn Sql) -> Result<Meta, Stop> {
    let mut m = Meta::default();
    for row in db.run("SELECT k, v FROM meta", &[])? {
        let (Param::Text(k), Param::Text(v)) = (&row[0], &row[1]) else {
            continue;
        };
        match k.as_str() {
            "workspace" => m.workspace = Some(v.clone()),
            "deleted" => m.deleted = true,
            "release" => m.release = v.parse().ok(),
            _ => {}
        }
    }
    Ok(m)
}

fn set_meta(db: &dyn Sql, k: &str, v: &str) -> Result<(), Stop> {
    db.run(
        "INSERT INTO meta(k, v) VALUES (?1, ?2) ON CONFLICT(k) DO UPDATE SET v = excluded.v",
        &[Param::Text(k.into()), Param::Text(v.into())],
    )?;
    Ok(())
}

/// Every row goes; the id stays, marked, so it is never created again.
fn tombstone(db: &dyn Sql) -> Result<(), Stop> {
    for t in ["entries", "parts", "revoked", "joins"] {
        db.run(&format!("DELETE FROM {t}"), &[])?;
    }
    db.run("DELETE FROM meta WHERE k NOT IN ('workspace')", &[])?;
    set_meta(db, "deleted", "1")
}

pub fn handle(
    db: &dyn Sql,
    req: &Request<'_>,
    now: jiff::Timestamp,
    trusted: &VerifyingKey,
) -> Response {
    match run(db, req, now, trusted) {
        Ok(r) => r,
        Err(Stop(r)) => r,
    }
}

fn run(
    db: &dyn Sql,
    req: &Request<'_>,
    now: jiff::Timestamp,
    trusted: &VerifyingKey,
) -> Result<Response, Stop> {
    let (id, route) = parse(req)?;
    if req.body.len() > MAX_REQUEST {
        return Err(stop_with(413, "over-limit", b"request"));
    }
    let cx = Ctx {
        db,
        req,
        id,
        ms: u64::try_from(now.as_millisecond()).unwrap_or(0),
        trusted,
    };
    for s in SCHEMA {
        db.run(s, &[])?;
    }
    if matches!(route, Route::Revoke(_) | Route::ReleaseSet | Route::State) {
        cx.admin()?;
    }
    let mut meta = meta(db)?;
    if meta.release.is_some_and(|at| cx.ms >= at) {
        tombstone(db)?;
        meta.deleted = true;
    }
    if meta.deleted {
        return match route {
            Route::State => Ok(ok(json!({"state": "deleted"}))),
            _ => Err(stop(410, "deleted")),
        };
    }
    let exists = meta.workspace.as_deref() == Some(hex(&id.0).as_str());
    match (&route, exists) {
        (Route::Create, _) => {}
        (_, false) => return Err(stop(404, "unknown-workspace")),
        _ => {}
    }
    match route {
        Route::Revoke(c) => {
            db.run(
                "INSERT OR IGNORE INTO revoked(computer) VALUES (?1)",
                &[Param::Blob(c.0.to_vec())],
            )?;
            return Ok(ok(json!({})));
        }
        Route::ReleaseSet => {
            let at = meta.release.unwrap_or(cx.ms + RELEASE_MS);
            set_meta(db, "release", &at.to_string())?;
            return Ok(ok(json!({"release": at})));
        }
        Route::State => {
            return Ok(ok(match meta.release {
                Some(at) => json!({"state": "release", "release": at}),
                None => json!({"state": "live"}),
            }));
        }
        Route::ReleaseCancel if cx.admin().is_ok() => {
            db.run("DELETE FROM meta WHERE k = 'release'", &[])?;
            return Ok(ok(json!({})));
        }
        _ => {}
    }
    let who = authenticate(&cx)?;
    if matches!(route, Route::Create) {
        return create(&cx, &who, exists);
    }
    let members = load_members(db)?;
    let access = access(&cx, &who, &members)?;
    match route {
        Route::Delete => {
            if access != Access::Recovery {
                return Err(stop(403, "recovery-needed"));
            }
            tombstone(db)?;
            Ok(ok(json!({})))
        }
        Route::PostEntries => {
            access.member()?;
            post_entries(&cx, &who, members, access == Access::Recovery)
        }
        Route::GetEntries(after) => {
            access.member()?;
            get_entries(&cx, after, meta.release)
        }
        Route::ReleaseCancel => {
            access.member()?;
            db.run("DELETE FROM meta WHERE k = 'release'", &[])?;
            Ok(ok(json!({})))
        }
        Route::JoinPost => join::post(&cx, &who),
        Route::JoinList => {
            access.member()?;
            join::list(&cx)
        }
        Route::JoinGet(n) => join::get(&cx, &who, access, n),
        Route::JoinChallenge(n) => {
            access.member()?;
            join::challenge(&cx, n)
        }
        Route::JoinReveal(n) => join::reveal(&cx, &who, n),
        Route::JoinDone(n) => join::done(&cx, &who, n),
        Route::JoinRefuse(n) => {
            access.member()?;
            join::refuse(&cx, n)
        }
        Route::Create | Route::Revoke(_) | Route::ReleaseSet | Route::State => unreachable!(),
    }
}

/// The ticket is the space's and the request is signed by the very key it names.
fn authenticate(cx: &Ctx<'_>) -> Result<Who, Stop> {
    let ticket = ticket::verify(cx.req.ticket, cx.trusted, cx.ms / 1000).map_err(refused)?;
    if ticket.workspace != cx.id {
        return Err(stop(401, "wrong-workspace"));
    }
    let key = request::verify(
        cx.req.auth,
        cx.req.method,
        cx.req.path_and_query,
        cx.req.body,
        cx.ms,
    )
    .map_err(refused)?;
    if key != ticket.computer {
        return Err(stop(401, "bad-signature"));
    }
    let revoked = cx.db.run(
        "SELECT 1 FROM revoked WHERE computer = ?1",
        &[Param::Blob(key.0.to_vec())],
    )?;
    if !revoked.is_empty() {
        return Err(stop(403, "revoked"));
    }
    Ok(Who {
        computer: key,
        ticket,
    })
}

/// What the signer may do: with the recovery proof, anything a member may; listed, the same; a
/// computer once listed and since removed, nothing; any other holder of a ticket, only the
/// approval exchange.
fn access(cx: &Ctx<'_>, who: &Who, members: &Members) -> Result<Access, Stop> {
    if let Some(h) = cx.req.recovery {
        request::verify_recovery(
            h,
            cx.req.method,
            cx.req.path_and_query,
            cx.req.body,
            cx.ms,
            &members.recovery(),
        )
        .map_err(refused)?;
        return Ok(Access::Recovery);
    }
    if members.is_listed(&who.computer) {
        Ok(Access::Member)
    } else if members.was_listed(&who.computer) {
        Err(stop(401, "removed"))
    } else {
        Ok(Access::Joiner)
    }
}

fn load_members(db: &dyn Sql) -> Result<Members, Stop> {
    let rows = db.run(
        "SELECT receipt FROM entries WHERE kind = ?1 ORDER BY receipt",
        &[Param::Int(i64::from(MEMBERSHIP))],
    )?;
    let mut members: Option<Members> = None;
    for row in rows {
        let e = Entry::from_bytes(&raw(db, int(&row[0]))?).map_err(refused)?;
        match members.as_mut() {
            None => members = Some(Members::from_genesis(&e).map_err(refused)?.1),
            Some(m) => m.apply(&e).map_err(refused)?,
        }
    }
    members.ok_or_else(|| stop(500, "storage"))
}

fn raw(db: &dyn Sql, receipt: i64) -> Result<Vec<u8>, Stop> {
    let mut out = Vec::new();
    for row in db.run(
        "SELECT bytes FROM parts WHERE receipt = ?1 ORDER BY idx",
        &[Param::Int(receipt)],
    )? {
        out.extend_from_slice(blob(&row[0]));
    }
    Ok(out)
}

fn store(db: &dyn Sql, e: &Entry, bytes: &[u8], at: u64) -> Result<(), Stop> {
    let rows = db.run(
        "INSERT INTO entries(author, seq, hash, kind, size, received_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6) RETURNING receipt",
        &[
            Param::Blob(e.author.0.to_vec()),
            Param::Int(e.seq as i64),
            Param::Blob(e.hash().to_vec()),
            Param::Int(i64::from(e.kind)),
            Param::Int(bytes.len() as i64),
            Param::Int(at as i64),
        ],
    )?;
    let receipt = int(&rows[0][0]);
    for (i, part) in bytes.chunks(PART).enumerate() {
        db.run(
            "INSERT INTO parts(receipt, idx, bytes) VALUES (?1, ?2, ?3)",
            &[
                Param::Int(receipt),
                Param::Int(i as i64),
                Param::Blob(part.to_vec()),
            ],
        )?;
    }
    Ok(())
}

fn create(cx: &Ctx<'_>, who: &Who, exists: bool) -> Result<Response, Stop> {
    let e = Entry::from_bytes(cx.req.body).map_err(refused)?;
    let (id, _) = Members::from_genesis(&e).map_err(refused)?;
    if id != cx.id {
        return Err(stop(400, "bad-genesis"));
    }
    if e.author != who.computer {
        return Err(stop(403, "not-yours"));
    }
    if exists {
        let held = cx.db.run("SELECT hash FROM entries WHERE seq = 1", &[])?;
        return match held.first() {
            Some(row) if blob(&row[0]) == e.hash() => Ok(ok(json!({}))),
            _ => Err(stop(409, "exists")),
        };
    }
    if clock_ahead(e.clock, cx.ms) {
        return Err(stop(422, "clock-ahead"));
    }
    if cx.req.body.len() as u64 > who.ticket.max_bytes {
        return Err(stop_with(413, "over-limit", b"bytes"));
    }
    set_meta(cx.db, "workspace", &hex(&id.0))?;
    store(cx.db, &e, cx.req.body, cx.ms)?;
    Ok(ok(json!({})))
}

/// The head of an author's log: its sequence, hash and receipt, as stored.
fn head(db: &dyn Sql, author: &Key) -> Result<Option<(u64, [u8; 32], i64)>, Stop> {
    let rows = db.run(
        "SELECT seq, hash, receipt FROM entries WHERE author = ?1 ORDER BY seq DESC LIMIT 1",
        &[Param::Blob(author.0.to_vec())],
    )?;
    Ok(rows.first().map(|r| {
        (
            int(&r[0]) as u64,
            blob(&r[1]).try_into().unwrap_or([0; 32]),
            int(&r[2]),
        )
    }))
}

/// What a batch has accepted so far but not yet written: each author's head, with its bytes.
type Pending = HashMap<Key, (u64, [u8; 32], Vec<u8>)>;

fn head_of(db: &dyn Sql, pending: &Pending, author: &Key) -> Result<Option<(u64, [u8; 32])>, Stop> {
    if let Some((s, h, _)) = pending.get(author) {
        return Ok(Some((*s, *h)));
    }
    Ok(head(db, author)?.map(|(s, h, _)| (s, h)))
}

fn author_head(db: &dyn Sql, pending: &Pending, author: &Key) -> Result<Stop, Stop> {
    let bytes = match pending.get(author) {
        Some((_, _, b)) => b.clone(),
        None => match head(db, author)? {
            Some((_, _, receipt)) => raw(db, receipt)?,
            None => Vec::new(),
        },
    };
    Ok(stop_with(409, "author-head", &bytes))
}

fn post_entries(
    cx: &Ctx<'_>,
    who: &Who,
    members: Members,
    recovery: bool,
) -> Result<Response, Stop> {
    let bad = || stop(400, "bad-body");
    let v: Value = serde_json::from_slice(cx.req.body).map_err(|_| bad())?;
    let raws: Vec<Vec<u8>> = v["entries"]
        .as_array()
        .ok_or_else(bad)?
        .iter()
        .map(|s| s.as_str().and_then(|s| B64.decode(s).ok()))
        .collect::<Option<_>>()
        .ok_or_else(bad)?;
    let recovery_key = members.recovery();
    let mut m = members;
    let mut used = int(&cx
        .db
        .run("SELECT COALESCE(SUM(size), 0) FROM entries", &[])?[0][0]) as u64;
    let mut pending = Pending::new();
    let mut held: HashMap<(Key, u64), [u8; 32]> = HashMap::new();
    let mut accepted: Vec<(Entry, Vec<u8>)> = Vec::new();
    for bytes in raws {
        let e = Entry::from_bytes(&bytes).map_err(refused)?;
        if e.workspace != cx.id {
            return Err(stop(400, "wrong-workspace"));
        }
        e.verify().map_err(refused)?;
        if e.author != who.computer && !(recovery && e.author == recovery_key) {
            return Err(stop(403, "not-yours"));
        }
        let hash = e.hash();
        let stored = match held.get(&(e.author, e.seq)) {
            Some(h) => Some(*h),
            None => cx
                .db
                .run(
                    "SELECT hash FROM entries WHERE author = ?1 AND seq = ?2",
                    &[Param::Blob(e.author.0.to_vec()), Param::Int(e.seq as i64)],
                )?
                .first()
                .map(|r| blob(&r[0]).try_into().unwrap_or([0; 32])),
        };
        if let Some(h) = stored {
            if h == hash {
                continue;
            }
            return Err(author_head(cx.db, &pending, &e.author)?);
        }
        let (hseq, hhash) = head_of(cx.db, &pending, &e.author)?.unwrap_or((0, [0; 32]));
        if e.seq != hseq + 1 || e.prev != hhash {
            return Err(author_head(cx.db, &pending, &e.author)?);
        }
        if clock_ahead(e.clock, cx.ms) {
            return Err(stop(422, "clock-ahead"));
        }
        if e.kind == MEMBERSHIP {
            let rec = Membership::from_bytes(&e.payload).map_err(refused)?;
            let epoch = match &rec.op {
                Op::Add { .. } => m.epoch(),
                Op::Remove { .. } => m.epoch() + 1,
                Op::Genesis { .. } => return Err(stop(400, "bad-chain")),
            };
            if rec.prev_membership != m.head() {
                return Err(stop(409, "membership-head"));
            }
            match &rec.op {
                Op::Add { .. } if !(recovery && e.author == recovery_key) => {
                    if m.computers().len() + 1 > usize::from(who.ticket.max_computers) {
                        return Err(stop_with(413, "over-limit", b"computers"));
                    }
                }
                Op::Remove { author, .. } => {
                    let at = head_of(cx.db, &pending, author)?.map_or(0, |(s, _)| s);
                    if m.check_removal(&e, at).is_err() {
                        return Err(author_head(cx.db, &pending, author)?);
                    }
                }
                _ => {}
            }
            if e.epoch != epoch {
                return Err(stop(412, "stale-epoch"));
            }
            m.apply(&e).map_err(refused)?;
        } else {
            m.check(&e).map_err(refused)?;
        }
        used += bytes.len() as u64;
        if used > who.ticket.max_bytes {
            return Err(stop_with(413, "over-limit", b"bytes"));
        }
        held.insert((e.author, e.seq), hash);
        pending.insert(e.author, (e.seq, hash, bytes.clone()));
        accepted.push((e, bytes));
    }
    for (e, bytes) in &accepted {
        store(cx.db, e, bytes, cx.ms)?;
    }
    Ok(ok(json!({"stored": accepted.len()})))
}

fn get_entries(cx: &Ctx<'_>, after: i64, release: Option<u64>) -> Result<Response, Stop> {
    const ROWS: usize = 1000;
    let rows = cx.db.run(
        "SELECT receipt, received_at, size FROM entries WHERE receipt > ?1 ORDER BY receipt LIMIT ?2",
        &[Param::Int(after), Param::Int(ROWS as i64 + 1)],
    )?;
    let mut more = rows.len() > ROWS;
    let mut bytes = 0usize;
    let mut out = Vec::new();
    for row in rows.iter().take(ROWS) {
        let size = int(&row[2]) as usize;
        if !out.is_empty() && bytes + size > PAGE {
            more = true;
            break;
        }
        bytes += size;
        out.push(json!({
            "receipt": int(&row[0]),
            "received_at": int(&row[1]),
            "entry": B64.encode(raw(cx.db, int(&row[0]))?),
        }));
    }
    Ok(ok(
        json!({"more": more, "release": release, "entries": out}),
    ))
}

/// The rate limit's key for a client's address: an IPv6 address cut to its /64, which one machine
/// or network usually holds whole, so it cannot take a fresh key per request; IPv4 as it is,
/// written as IPv4 even when it arrives as an IPv4-mapped IPv6 address.
pub fn limit_key(address: &str) -> String {
    match address.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V6(v6)) => match v6.to_ipv4_mapped() {
            Some(v4) => v4.to_string(),
            None => {
                let s = v6.segments();
                format!("{:x}:{:x}:{:x}:{:x}::/64", s[0], s[1], s[2], s[3])
            }
        },
        _ => address.to_string(),
    }
}
