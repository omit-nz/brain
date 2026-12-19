//! A commit: checked whole, then written. The caller's transaction makes the writes one.

use std::collections::HashSet;

use brain_wire::{
    AccessWrite, Commit, Conflicted, Entry, Listed, MOST_BLOB_BYTES, MOST_ENTRY_BYTES, Refused,
    Request, Right, Wire,
};

use super::Then;
use super::access::{self, Signed, live};
use super::cut;
use super::store::{self, MOST_INTEGER, State};
use crate::route::Route;
use crate::sql::{Result, Sql};

/// Why a commit is not taken: a refusal, or a 409 that says where the log is.
enum No {
    Refused(Refused),
    Behind,
}

impl From<Refused> for No {
    fn from(refused: Refused) -> No {
        No::Refused(refused)
    }
}

type Judged<T> = Result<std::result::Result<T, No>>;

/// What is left to write once every check has passed; none for a byte identical resend.
struct Taken {
    state: State,
    entries: Vec<Entry>,
    access: Option<AccessWrite>,
}

pub(crate) fn take(
    db: &dyn Sql,
    now_ms: u64,
    route: &Route,
    req: &Request,
    creator_is_team_admin: bool,
) -> Result<Then> {
    let signed = match access::signed(db, now_ms, req)? {
        Ok(signed) => signed,
        Err(refused) => return Ok(access::refuse(refused)),
    };
    let state = store::state(db)?;
    let may_create = creator_is_team_admin || route.log == route.org;
    match judge(db, now_ms, route, req, &signed, state, may_create)? {
        Ok(taken) => {
            if let Some(taken) = taken {
                store::ensure(db)?;
                let before = store::access_list(db)?;
                write(db, now_ms, route, taken)?;
                cut::committed(db, now_ms, route, &before)?;
            }
            signed.remember(db, now_ms)?;
            Ok(Then::Reply(brain_wire::Response {
                status: 200,
                body: Vec::new(),
            }))
        }
        Err(No::Refused(refused)) => Ok(access::refuse(refused)),
        Err(No::Behind) => {
            let conflicted = Conflicted {
                head: state.map(|s| s.head).unwrap_or_default(),
                version: state.map_or(0, |s| s.version),
            };
            Ok(access::reply(Refused::Conflict.status(), &conflicted))
        }
    }
}

fn parse(body: &[u8]) -> std::result::Result<Commit, Refused> {
    if body.len() > MOST_BLOB_BYTES {
        return Err(Refused::TooLarge);
    }
    let commit = Commit::from_bytes(body)?;
    if commit
        .entries
        .iter()
        .any(|entry| entry.to_bytes().len() > MOST_ENTRY_BYTES)
    {
        return Err(Refused::TooLarge);
    }
    if commit.entries.is_empty() && commit.access.is_none() {
        return Err(Refused::Malformed);
    }
    Ok(commit)
}

/// The right a list being written gives `key`.
fn right_in(keys: &[Listed], now_ms: u64, key: &[u8; 32]) -> Option<Right> {
    keys.iter()
        .find(|listed| &listed.key == key && live(listed, now_ms))
        .map(|listed| listed.right)
}

fn writes(right: Option<Right>) -> bool {
    matches!(right, Some(Right::Write | Right::Admin))
}

fn judge(
    db: &dyn Sql,
    now_ms: u64,
    route: &Route,
    req: &Request,
    signed: &Signed,
    state: Option<State>,
    may_create: bool,
) -> Judged<Option<Taken>> {
    let commit = match parse(&req.body) {
        Ok(commit) => commit,
        Err(refused) => return Ok(Err(refused.into())),
    };
    // The first commit is judged by its own list: there is no other yet.
    let first: &[Listed] = commit.access.as_ref().map_or(&[], |a| &a.keys);
    let signer = match state {
        Some(_) => access::right_of(db, now_ms, &signed.key)?,
        None => right_in(first, now_ms, &signed.key).filter(|r| *r == Right::Admin && may_create),
    };
    let may_change = commit.access.is_none() || signer == Some(Right::Admin);
    if !writes(signer) || !may_change {
        return Ok(Err(Refused::Unlisted.into()));
    }
    for entry in &commit.entries {
        if entry.org != route.org || entry.log != route.log {
            return Ok(Err(Refused::Malformed.into()));
        }
        if let Err(refused) = entry.verify() {
            return Ok(Err(refused.into()));
        }
    }
    if let Some(state) = state
        && resent(db, &state, &commit)?
    {
        return Ok(Ok(None));
    }
    let now = state.unwrap_or(State {
        epoch: 1,
        version: 0,
        head: Default::default(),
    });
    let mut next = now;
    if let Some(write) = &commit.access {
        let most_seq = now.head.seq + commit.entries.len() as u64;
        if let Err(no) = check_access(write, &now, state.is_none(), now_ms, most_seq) {
            return Ok(Err(no));
        }
        next.epoch = write.epoch;
        next.version += 1;
    }
    let mut epoch = now.epoch;
    for entry in &commit.entries {
        if next.head.extend(entry).is_err() || entry.epoch < epoch || entry.epoch > next.epoch {
            return Ok(Err(No::Behind));
        }
        epoch = entry.epoch;
        let author = match state {
            Some(_) => access::right_of(db, now_ms, &entry.author)?,
            None => right_in(first, now_ms, &entry.author),
        };
        if !writes(author) {
            return Ok(Err(Refused::Unlisted.into()));
        }
        for hash in &entry.blobs {
            if !store::holds(db, hash)? {
                return Ok(Err(Refused::NotFound.into()));
            }
        }
    }
    Ok(Ok(Some(Taken {
        state: next,
        entries: commit.entries,
        access: commit.access,
    })))
}

/// Whether this commit is already in the log, byte for byte, list included.
fn resent(db: &dyn Sql, state: &State, commit: &Commit) -> Result<bool> {
    for entry in &commit.entries {
        let sql = "SELECT 1 FROM entries WHERE seq = ? AND bytes = ?";
        let args = [store::int(entry.seq), store::blob(&entry.to_bytes())];
        if store::first(db, sql, &args)?.is_none() {
            return Ok(false);
        }
    }
    let Some(write) = &commit.access else {
        return Ok(true);
    };
    let mut keys = write.keys.clone();
    keys.sort_by_key(|listed| listed.key);
    Ok(write.replaces.checked_add(1) == Some(state.version)
        && write.epoch == state.epoch
        && keys == store::access_list(db)?)
}

fn check_access(
    write: &AccessWrite,
    now: &State,
    first: bool,
    now_ms: u64,
    most_seq: u64,
) -> std::result::Result<(), No> {
    if write.replaces != now.version || write.epoch < now.epoch {
        return Err(No::Behind);
    }
    let raised = write.epoch - now.epoch;
    let mut seen = HashSet::new();
    let sound = write.keys.iter().all(|listed| {
        let reaches = match listed.right {
            Right::Removed { until_seq, .. } => until_seq <= most_seq,
            _ => true,
        };
        reaches && listed.not_after.is_none_or(|end| end <= MOST_INTEGER) && seen.insert(listed.key)
    });
    let admin = write
        .keys
        .iter()
        .any(|listed| listed.right == Right::Admin && live(listed, now_ms));
    if raised > u32::from(!first) || !sound || !admin {
        return Err(Refused::Malformed.into());
    }
    Ok(())
}

fn write(db: &dyn Sql, now_ms: u64, route: &Route, taken: Taken) -> Result<()> {
    for entry in &taken.entries {
        let args = [store::int(entry.seq), store::blob(&entry.to_bytes())];
        db.exec("INSERT INTO entries(seq, bytes) VALUES(?, ?)", &args)?;
    }
    if let Some(access) = &taken.access {
        store::replace_access(db, now_ms, &access.keys)?;
    }
    store::set_state(db, route.log, &taken.state)
}
