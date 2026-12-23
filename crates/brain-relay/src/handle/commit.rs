//! A commit: checked whole, then written. The caller's transaction makes the writes one.

use std::collections::HashSet;

use brain_wire::{
    AccessWrite, Commit, Conflicted, Entry, Listed, MOST_BLOB_BYTES, MOST_BLOBS, MOST_ENTRY_BYTES,
    Refused, Request, Right, TeamKeys, Wire,
};

use super::Then;
use super::access::{self, live};
use super::store::{self, MOST_INTEGER, State};
use super::{cut, owners, room};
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
    /// The rows of the team that a folder's first commit starts with.
    team: Option<TeamKeys>,
    state: State,
    entries: Vec<Entry>,
    access: Option<AccessWrite>,
}

pub(crate) fn take(
    db: &dyn Sql,
    now_ms: u64,
    route: &Route,
    req: &Request,
    team: Option<&TeamKeys>,
) -> Result<Then> {
    let signed = match access::signed(db, now_ms, req)? {
        Ok(signed) => signed,
        Err(refused) => return Ok(access::refuse(refused)),
    };
    let state = store::state(db)?;
    // What the signer may do on a log that is made. A log not made yet lists no one.
    let held = match state {
        Some(_) => access::right_of(db, now_ms, &signed.key)?,
        None => None,
    };
    let signer = Signer {
        key: signed.key,
        held,
    };
    match judge(db, now_ms, route, req, &signer, state, team)? {
        Ok(taken) => {
            if let Some(taken) = taken {
                store::ensure(db)?;
                // Only a commit that carries a list changes who is in the team.
                let before = store::access_list(db)?;
                let grows = grows(&taken, &before);
                if !room::take(db, now_ms, &signed.key, req.body.len() as u64, grows)? {
                    signed.remember(db, now_ms)?;
                    return Ok(access::refuse(Refused::Rate));
                }
                let before = taken.access.is_some().then_some(before);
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

/// What a commit adds to the log: its entries, and a row for each removal that is new. A list
/// alone that only drops keys adds nothing, so it is taken by a full log.
fn grows(taken: &Taken, before: &[Listed]) -> u64 {
    let entries: usize = taken.entries.iter().map(|e| e.to_bytes().len()).sum();
    let list = taken.access.iter().flat_map(|access| &access.keys);
    let removed = list.filter(|l| matches!(l.right, Right::Removed { .. }) && !before.contains(l));
    entries as u64 + room::ROW_BYTES * removed.count() as u64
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
    team: Option<&TeamKeys>,
) -> Judged<Option<Taken>> {
    // A log that is made judges its signer before the body is read. So a signer who lost the
    // right gets 403, also for a resend of what it wrote while it had it.
    if state.is_some() && !writes(by.held) {
        return Ok(Err(Refused::Unlisted.into()));
    }
    let mut commit = match parse(&req.body) {
        Ok(commit) => commit,
        Err(refused) => return Ok(Err(refused.into())),
    };
    // The first commit is judged by its own list: there is no other yet.
    let incoming: &[Listed] = commit.access.as_ref().map_or(&[], |a| &a.keys);
    let on_team = route.log == route.org;
    let may_create = on_team || team.is_some_and(|team| team.admins.contains(&by.key));
    let signer = match state {
        Some(_) => by.held,
        None => right_in(incoming, now_ms, &by.key).filter(|r| *r == Right::Admin && may_create),
    };
    let may_change = commit.access.is_none() || signer == Some(Right::Admin);
    if !writes(signer) || !may_change {
        return Ok(Err(Refused::Unlisted.into()));
    }
    // A log starts with its first entry, never with a list alone.
    if state.is_none() && commit.entries.is_empty() {
        return Ok(Err(Refused::Malformed.into()));
    }
    // What a new folder starts with is the team's, and what a new team starts with is its own.
    let team = team.filter(|_| state.is_none() && !on_team);
    let list = match (&commit.access, state, team) {
        (None, ..) => Vec::new(),
        (Some(write), Some(_), _) => {
            owners::merged(db, on_team, &write.keys, &store::access_list(db)?)?
        }
        (Some(write), None, Some(team)) => {
            owners::merged(db, on_team, &write.keys, &owners::rows(team))?
        }
        (Some(write), None, None) => write.keys.clone(),
    };
    for entry in &commit.entries {
        if entry.org != route.org || entry.log != route.log {
            return Ok(Err(Refused::Malformed.into()));
        }
        if let Err(refused) = entry.verify() {
            return Ok(Err(refused.into()));
        }
    }
    if let Some(state) = state
        && resent(db, &state, &commit, &list)?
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
        if let Err(no) = check_access(write, &list, &now, state.is_none(), now_ms, most_seq) {
            return Ok(Err(no));
        }
        if state.is_none() && on_team && !starts_a_team(&list) {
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
            None => right_in(&list, now_ms, &entry.author),
        };
        // An entry under a raised epoch is by a key the new list still lets write. The signer is
        // excepted: a computer removing itself writes the `NewEpoch` of its own removal.
        let dropped = entry.epoch > now.epoch
            && entry.author != by.key
            && !writes(right_in(&list, now_ms, &entry.author));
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
    if let Some(write) = &mut commit.access {
        write.keys = list;
    }
    Ok(Ok(Some(Taken {
        team: team.cloned(),
        state: next,
        entries: commit.entries,
        access: commit.access,
    })))
}

/// Whether each `Removed` right names the hash of the entry it ends at, held or in this commit,
/// so a removed key is never told a head no entry has.
fn ends_match(db: &dyn Sql, write: &AccessWrite, head: u64, entries: &[Entry]) -> Result<bool> {
    for listed in &write.keys {
        let Right::Removed { until_seq, hash } = listed.right else {
            continue;
        };
        let held = match until_seq.checked_sub(head + 1) {
            Some(n) => entries.get(n as usize).map_or([0; 32], Entry::hash),
            None => store::hash_at(db, until_seq)?,
        };
        if hash != held {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether this commit is already in the log, byte for byte, with the list it left: `list`, by
/// key.
fn resent(db: &dyn Sql, state: &State, commit: &Commit, list: &[Listed]) -> Result<bool> {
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
    Ok(write.replaces.checked_add(1) == Some(state.version)
        && write.epoch == state.epoch
        && list == store::access_list(db)?)
}

/// Whether a team's first list has one recovery key and gives nobody an `Admin` or `Recover` that
/// ends.
fn starts_a_team(list: &[Listed]) -> bool {
    let kits = list.iter().filter(|l| l.right == Right::Recover).count();
    let ends =
        |l: &Listed| matches!(l.right, Right::Admin | Right::Recover) && l.not_after.is_some();
    kits == 1 && !list.iter().any(ends)
}

/// `list` is what `write` leaves once the relay has kept its own rows.
fn check_access(
    write: &AccessWrite,
    list: &[Listed],
    now: &State,
    first: bool,
    now_ms: u64,
    most_seq: u64,
) -> std::result::Result<(), No> {
    if write.epoch == 0 {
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
            _ => true,
        };
        reaches && listed.not_after.is_none_or(|end| end <= MOST_INTEGER) && seen.insert(listed.key)
    });
    let admin = list
        .iter()
        .any(|listed| listed.right == Right::Admin && live(listed, now_ms));
    if raised > u32::from(!first) || !sound || !admin {
        return Err(Refused::Malformed.into());
    }
    if list.len() > owners::MOST_LISTED {
        return Err(Refused::TooLarge.into());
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
        if let (Some(first), Some(last)) = (taken.entries.first(), taken.entries.last()) {
            let args = [first.seq, last.seq, now_ms].map(store::int);
            let sql = "INSERT INTO arrivals(first, last, at_ms) VALUES(?, ?, ?)";
            db.exec(sql, &args)?;
        }
    }
    if let Some(team) = &taken.team {
        owners::hold(db, team.number, team.version)?;
    }
    store::set_state(db, route.org, route.log, &taken.state)
}
