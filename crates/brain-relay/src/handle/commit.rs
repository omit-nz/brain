//! A commit: checked whole, then written. The caller's transaction makes the writes one.

use std::collections::HashSet;

use brain_wire::{
    AccessWrite, Commit, Conflicted, Entry, Listed, MOST_BLOB_BYTES, MOST_BLOBS, MOST_ENTRY_BYTES,
    MOST_KEYS, Refused, Request, Right, Wire,
};

use super::Then;
use super::access::{self, live};
use super::cut;
use super::store::{self, Hashes, MOST_INTEGER, State};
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

/// Who signed the request, and what a made log lets them do.
struct Signer {
    key: [u8; 32],
    held: Option<Right>,
}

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
    // What the signer may do on a log that is made. A log not made yet lists no one.
    let held = match state {
        Some(_) => access::right_of(db, now_ms, &signed.key)?,
        None => None,
    };
    let signer = Signer {
        key: signed.key,
        held,
    };
    match judge(db, now_ms, route, req, &signer, state, may_create)? {
        Ok(taken) => {
            if let Some(taken) = taken {
                store::ensure(db)?;
                // Only a commit that carries a list changes who is in the team.
                let before = match taken.access {
                    Some(_) => Some(store::access_list(db)?),
                    None => None,
                };
                write(db, now_ms, route, taken)?;
                cut::committed(db, now_ms, route, before.as_deref())?;
            }
            signed.remember(db, now_ms)?;
            Ok(Then::Reply(brain_wire::Response {
                status: 200,
                body: Vec::new(),
            }))
        }
        Err(no) => {
            // A writer's refused commit is not taken later either. No other key writes a row.
            if writes(held) {
                signed.remember(db, now_ms)?;
            }
            Ok(refused(no, state))
        }
    }
}

fn refused(no: No, state: Option<State>) -> Then {
    match no {
        No::Refused(refused) => access::refuse(refused),
        No::Behind => {
            let conflicted = Conflicted {
                head: state.map(|s| s.head).unwrap_or_default(),
                version: state.map_or(0, |s| s.version),
            };
            access::reply(Refused::Conflict.status(), &conflicted)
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
        .any(|entry| entry.to_bytes().len() > MOST_ENTRY_BYTES || entry.blobs.len() > MOST_BLOBS)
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
    by: &Signer,
    state: Option<State>,
    may_create: bool,
) -> Judged<Option<Taken>> {
    // The signer is judged before the body is read. So a signer who lost the right gets 403, also
    // for a resend of what it wrote while it had it.
    let may_sign = match state {
        Some(_) => writes(by.held),
        None => may_create,
    };
    if !may_sign {
        return Ok(Err(Refused::Unlisted.into()));
    }
    let commit = match parse(&req.body) {
        Ok(commit) => commit,
        Err(refused) => return Ok(Err(refused.into())),
    };
    // The first commit is judged by its own list: there is no other yet.
    let incoming: &[Listed] = commit.access.as_ref().map_or(&[], |a| &a.keys);
    let signer = match state {
        Some(_) => by.held,
        None => right_in(incoming, now_ms, &by.key).filter(|r| *r == Right::Admin),
    };
    let may_change = commit.access.is_none() || signer == Some(Right::Admin);
    if !writes(signer) || !may_change {
        return Ok(Err(Refused::Unlisted.into()));
    }
    // A log starts with its first entry, never with a list alone.
    if state.is_none() && commit.entries.is_empty() {
        return Ok(Err(Refused::Malformed.into()));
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
        if let Err(no) = check_access(write, &now, state.is_none(), most_seq) {
            return Ok(Err(no));
        }
        // A folder does not hear of an end that passes on the team log, so an end stands on the
        // folder's own row.
        if route.log == route.org && write.keys.iter().any(|row| row.not_after.is_some()) {
            return Ok(Err(Refused::Malformed.into()));
        }
        // The team log's own list takes a cut key back, so only a folder can be left without one.
        if state.is_some() && route.log != route.org && !has_admin(db, &write.keys)? {
            return Ok(Err(Refused::Malformed.into()));
        }
        next.epoch = write.epoch;
        next.version += 1;
    }
    let mut epoch = now.epoch;
    let made = store::made(db)?;
    for entry in &commit.entries {
        if next.head.extend(entry).is_err() || entry.epoch < epoch || entry.epoch > next.epoch {
            return Ok(Err(No::Behind));
        }
        epoch = entry.epoch;
        let author = match state {
            Some(_) => access::right_of(db, now_ms, &entry.author)?,
            None => right_in(incoming, now_ms, &entry.author),
        };
        // An entry under a raised epoch is by a key the new list still lets write. The signer is
        // excepted: a computer removing itself writes the `NewEpoch` of its own removal.
        let dropped = entry.epoch > now.epoch
            && entry.author != by.key
            && !writes(right_in(incoming, now_ms, &entry.author));
        if !writes(author) || dropped {
            return Ok(Err(Refused::Unlisted.into()));
        }
        for hash in &entry.blobs {
            let sql = "SELECT 1 FROM blobs WHERE id = ?";
            if !made || store::first(db, sql, &[store::blob(hash)])?.is_none() {
                return Ok(Err(Refused::NotFound.into()));
            }
        }
    }
    if let Some(write) = &commit.access
        && !ends_match(db, write, now.head.seq, &commit.entries)?
    {
        return Ok(Err(Refused::Malformed.into()));
    }
    Ok(Ok(Some(Taken {
        state: next,
        entries: commit.entries,
        access: commit.access,
    })))
}

/// Whether each `Removed` right names the hash of the entry it ends at, held or in this commit,
/// so a removed key is never told a head no entry has.
fn ends_match(db: &dyn Sql, write: &AccessWrite, head: u64, entries: &[Entry]) -> Result<bool> {
    let mut hashes = Hashes::default();
    for listed in &write.keys {
        let Right::Removed { until_seq, hash } = listed.right else {
            continue;
        };
        let held = hashes.at(until_seq, || match until_seq.checked_sub(head + 1) {
            Some(n) => Ok(entries.get(n as usize).map_or([0; 32], Entry::hash)),
            None => store::hash_at(db, until_seq),
        })?;
        if hash != held {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether this commit is already in the log, byte for byte, list included.
fn resent(db: &dyn Sql, state: &State, commit: &Commit) -> Result<bool> {
    // Held entries are a resend only in the order they are held in.
    if commit
        .entries
        .windows(2)
        .any(|pair| pair[0].seq.checked_add(1) != Some(pair[1].seq))
    {
        return Ok(false);
    }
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

/// Whether `listed` is an Admin with no end: once the last one ended nobody could change the list.
fn stays_admin(listed: &Listed) -> bool {
    listed.right == Right::Admin && listed.not_after.is_none()
}

/// Whether `keys` lists an Admin that stays and that the team has not cut here.
fn has_admin(db: &dyn Sql, keys: &[Listed]) -> Result<bool> {
    for listed in keys {
        if stays_admin(listed) && !cut::holds(db, &listed.key)? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn check_access(
    write: &AccessWrite,
    now: &State,
    first: bool,
    most_seq: u64,
) -> std::result::Result<(), No> {
    if write.epoch == 0 || write.keys.len() > MOST_KEYS {
        return Err(Refused::Malformed.into());
    }
    if write.replaces != now.version || write.epoch < now.epoch {
        return Err(No::Behind);
    }
    let raised = write.epoch - now.epoch;
    let mut seen = HashSet::new();
    let sound = write.keys.iter().all(|listed| {
        let reaches = match listed.right {
            Right::Removed { until_seq, .. } => until_seq <= most_seq,
            // It would leave the list without its recovery key once the end passed.
            Right::Recover => listed.not_after.is_none(),
            _ => true,
        };
        reaches && listed.not_after.is_none_or(|end| end <= MOST_INTEGER) && seen.insert(listed.key)
    });
    let admin = write.keys.iter().any(stays_admin);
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
    store::set_state(db, route.org, route.log, &taken.state)
}
