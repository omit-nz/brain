//! The `Admin` and `Recover` rows. The team object guards them, since the relay reads no entry and
//! so cannot tell an honest list from a rewritten one: only `POST /owners` lowers or changes one.
//! Every folder object keeps a copy.

use std::collections::HashSet;

use brain_wire::{
    Conflicted, FRESH_MS, Id, Listed, Owners, Refused, Request, Right, TeamKeys, Wire,
};

use super::store::{self, State};
use super::{Then, access, cut, room};
use crate::recovery;
use crate::route::Route;
use crate::sql::{Result, Sql};

/// The most rows a client's access list leaves, those the relay keeps included.
pub(crate) const MOST_LISTED: usize = 1600;

/// The most folder logs of one organisation. With `MOST_LISTED` it bounds what the team object
/// keeps of them.
const MOST_FOLDERS: usize = 1000;

fn guarded(right: Right) -> bool {
    matches!(right, Right::Admin | Right::Recover)
}

/// The list a client's write leaves over `held`, by key. A guarded row stays as it is held,
/// whatever the client says of it, and the rest is taken, so an honest computer that is behind is
/// never stopped. On the team log a key may become `Admin`, but not one that `/owners` lowered.
/// Anywhere else, or with an end, a key listed as `Admin` keeps the row it has or is a reader.
pub(crate) fn merged(
    db: &dyn Sql,
    on_team: bool,
    keys: &[Listed],
    held: &[Listed],
) -> Result<Vec<Listed>> {
    let mut list: Vec<Listed> = held
        .iter()
        .filter(|listed| guarded(listed.right))
        .cloned()
        .collect();
    let kept: HashSet<[u8; 32]> = list.iter().map(|listed| listed.key).collect();
    for listed in keys.iter().filter(|listed| !kept.contains(&listed.key)) {
        let row = || held.iter().find(|h| h.key == listed.key).cloned();
        let taken = match listed.right {
            Right::Admin if on_team && listed.not_after.is_none() && !lowered(db, &listed.key)? => {
                Some(listed.clone())
            }
            Right::Admin => Some(row().unwrap_or(Listed {
                right: Right::Read,
                ..listed.clone()
            })),
            Right::Recover => row(),
            _ => Some(listed.clone()),
        };
        list.extend(taken);
    }
    list.sort_by_key(|listed| listed.key);
    Ok(list)
}

/// Whether the last `/owners` to say anything of `key` took its `Admin`.
fn lowered(db: &dyn Sql, key: &[u8; 32]) -> Result<bool> {
    let sql = "SELECT 1 FROM lowered WHERE key = ?";
    Ok(store::made(db)? && store::first(db, sql, &[store::blob(key)])?.is_some())
}

fn row(key: &[u8; 32], right: Right) -> Listed {
    Listed {
        key: *key,
        right,
        not_after: None,
    }
}

/// `keys` as the rows of a list.
pub(crate) fn rows(keys: &TeamKeys) -> Vec<Listed> {
    let admins = keys.admins.iter().map(|key| row(key, Right::Admin));
    admins
        .chain([row(&keys.recovery, Right::Recover)])
        .collect()
}

/// `held` with exactly the guarded rows of `keys`: any other `Admin` is a reader, any other
/// `Recover` is dropped.
fn with_rows(held: Vec<Listed>, keys: &TeamKeys) -> Vec<Listed> {
    let mut list = rows(keys);
    let named: HashSet<[u8; 32]> = list.iter().map(|listed| listed.key).collect();
    for mut listed in held {
        if named.contains(&listed.key) || listed.right == Right::Recover {
            continue;
        }
        if listed.right == Right::Admin {
            listed.right = Right::Read;
        }
        list.push(listed);
    }
    list.sort_by_key(|listed| listed.key);
    list
}

/// The guarded rows of a list, by key.
fn guarded_rows(list: &[Listed]) -> Vec<([u8; 32], Right)> {
    let mut rows: Vec<_> = list
        .iter()
        .filter(|listed| guarded(listed.right))
        .map(|listed| (listed.key, listed.right))
        .collect();
    rows.sort_by_key(|(key, _)| *key);
    rows
}

/// The number of the last `Owners` this object holds, and on a folder log the team log's access
/// version that came with it.
fn held(db: &dyn Sql) -> Result<(u64, u64)> {
    if !store::made(db)? {
        return Ok((0, 0));
    }
    let row = store::first(db, "SELECT number, version FROM owners", &[])?;
    row.map_or(Ok((0, 0)), |row| {
        Ok((store::as_u64(&row[0])?, store::as_u64(&row[1])?))
    })
}

pub(crate) fn number(db: &dyn Sql) -> Result<u64> {
    Ok(held(db)?.0)
}

pub(crate) fn hold(db: &dyn Sql, number: u64, version: u64) -> Result<()> {
    let args = [store::int(number), store::int(version)];
    db.exec(
        "INSERT OR REPLACE INTO owners(one, number, version) VALUES(1, ?, ?)",
        &args,
    )?;
    Ok(())
}

/// `POST /owners`. The whole of what may change a guarded row that is there: signed by an `Admin`
/// key that stays one, and by the kit the list has now, or by a released kit alone. Taken at any access version and epoch, so
/// a stolen computer that keeps writing cannot hold it off.
pub fn post_owners(db: &dyn Sql, now_ms: u64, route: &Route, req: &Request) -> Result<Then> {
    let (signed, right) = match access::admit(db, now_ms, req)? {
        Ok(admitted) => admitted,
        Err(refused) => return Ok(access::refuse(refused)),
    };
    let alone = right == Right::Recover && recovery::released(db, now_ms)?;
    let state = store::state(db)?.filter(|_| right == Right::Admin || alone);
    let Some(state) = state else {
        return Ok(access::refuse(Refused::Unlisted));
    };
    let owners = match judge(db, now_ms, route, req, &signed.key)? {
        Ok(owners) => owners,
        Err(Refused::Conflict) => {
            let conflicted = Conflicted {
                head: state.head,
                version: state.version,
            };
            return Ok(access::reply(Refused::Conflict.status(), &conflicted));
        }
        Err(refused) => return Ok(access::refuse(refused)),
    };
    signed.remember(db, now_ms)?;

    let before = store::access_list(db)?;
    let next = State {
        version: state.version + 1,
        ..state
    };
    let keys = TeamKeys {
        number: owners.number,
        version: next.version,
        admins: owners.admins,
        recovery: owners.recovery,
    };
    for listed in before.iter().filter(|l| l.right == Right::Admin) {
        let sql = "INSERT OR IGNORE INTO lowered(key) VALUES(?)";
        db.exec(sql, &[store::blob(&listed.key)])?;
    }
    for key in &keys.admins {
        db.exec("DELETE FROM lowered WHERE key = ?", &[store::blob(key)])?;
    }
    store::replace_access(db, now_ms, &with_rows(before.clone(), &keys))?;
    store::set_state(db, route.org, route.log, &next)?;
    hold(db, keys.number, 0)?;
    // Released once, and the start of a kit no longer the team's counts for nothing.
    if alone || !before.contains(&row(&keys.recovery, Right::Recover)) {
        recovery::end(db)?;
    }
    room::give(db, &keys.admins)?;
    cut::committed(db, now_ms, route, Some(&before))?;
    Ok(Then::Reply(brain_wire::Response {
        status: 200,
        body: Vec::new(),
    }))
}

fn judge(
    db: &dyn Sql,
    now_ms: u64,
    route: &Route,
    req: &Request,
    signer: &[u8; 32],
) -> Result<std::result::Result<Owners, Refused>> {
    if req.body.len() > 128 + 32 * MOST_LISTED {
        return Ok(Err(Refused::TooLarge));
    }
    let owners = match Owners::from_bytes(&req.body) {
        Ok(owners) => owners,
        Err(refused) => return Ok(Err(refused)),
    };
    let kit = store::access_list(db)?
        .into_iter()
        .find(|listed| listed.right == Right::Recover);
    // A released kit names the computers it lets in, and stays the kit.
    let may = |kit: &Listed| match kit.key == *signer {
        true => owners.recovery == *signer,
        false => owners.admins.contains(signer),
    };
    let Some(kit) = kit.filter(may) else {
        return Ok(Err(Refused::Unlisted));
    };
    if owners.admins.is_empty() {
        return Ok(Err(Refused::Malformed));
    }
    if let Err(refused) = owners.verify(&kit.key, route.org) {
        return Ok(Err(refused));
    }
    let mut seen = HashSet::from([owners.recovery]);
    if !owners.admins.iter().all(|key| seen.insert(*key)) {
        return Ok(Err(Refused::Malformed));
    }
    // The kit's own row leaves room for one fewer.
    if owners.admins.len() >= MOST_LISTED {
        return Ok(Err(Refused::TooLarge));
    }
    if owners.at_ms.abs_diff(now_ms) > FRESH_MS {
        return Ok(Err(Refused::Stale));
    }
    if number(db)?.checked_add(1) != Some(owners.number) {
        return Ok(Err(Refused::Conflict));
    }
    Ok(Ok(owners))
}

/// The guarded rows of the team log, once it has a recovery key.
fn team_keys(db: &dyn Sql) -> Result<Option<TeamKeys>> {
    let Some(state) = store::state(db)? else {
        return Ok(None);
    };
    let list = store::access_list(db)?;
    let of = |right| list.iter().filter(move |l| l.right == right).map(|l| l.key);
    let Some(recovery) = of(Right::Recover).next() else {
        return Ok(None);
    };
    Ok(Some(TeamKeys {
        number: number(db)?,
        version: state.version,
        admins: of(Right::Admin).collect(),
        recovery,
    }))
}

/// What the shell asks the team object before the first commit to `log`, whose request `key` has
/// signed: the rows the folder starts with, for a key that is `Admin` now. The log counts among
/// the organisation's from here on, so logs made at once cannot pass the most there may be.
pub fn new_folder(
    db: &dyn Sql,
    now_ms: u64,
    key: &[u8; 32],
    log: Id,
) -> Result<std::result::Result<TeamKeys, Refused>> {
    if !access::is_admin(db, now_ms, key)? {
        return Ok(Err(Refused::Unlisted));
    }
    let Some(keys) = team_keys(db)? else {
        return Ok(Err(Refused::Unlisted));
    };
    let folders = folders(db)?;
    if !folders.contains(&log) {
        if folders.len() >= MOST_FOLDERS {
            return Ok(Err(Refused::TooLarge));
        }
        let sql = "INSERT INTO seen(log, head_seq, head_hash, access_version) VALUES(?, 0, ?, 0)";
        db.exec(sql, &[store::text(log), store::blob(&[0; 32])])?;
    }
    Ok(Ok(keys))
}

/// Every folder log the team object knows.
fn folders(db: &dyn Sql) -> Result<Vec<Id>> {
    let sql = "SELECT seen.log FROM seen JOIN log ON seen.log != log.org";
    let rows = db.exec(sql, &[])?;
    rows.iter().map(|row| store::as_id(&row[0])).collect()
}

/// Owes every folder the team's rows, when the list that replaced `before` has others or came
/// with an `/owners`, which gives new room.
pub(crate) fn owe_folders(db: &dyn Sql, before: &[Listed], named: bool) -> Result<()> {
    let Some(keys) = team_keys(db)? else {
        return Ok(());
    };
    if named || guarded_rows(before) != guarded_rows(&rows(&keys)) {
        for log in folders(db)? {
            cut::owe_keys(db, log, &keys)?;
        }
    }
    Ok(())
}

/// Owes `log` the team's rows, when its report shows others.
pub(crate) fn owe_if_other(db: &dyn Sql, log: Id, readers: &[Listed]) -> Result<()> {
    let team = store::ids(db)?.map(|(org, _)| org);
    match team_keys(db)?.filter(|_| team != Some(log)) {
        Some(keys) if guarded_rows(readers) != guarded_rows(&rows(&keys)) => {
            cut::owe_keys(db, log, &keys)
        }
        _ => Ok(()),
    }
}

/// The folder object taking the team's rows. What is older than what it holds changes nothing.
pub fn take_keys(db: &dyn Sql, now_ms: u64, keys: &TeamKeys) -> Result<()> {
    if store::state(db)?.is_none() {
        // Its first commit takes the rows there are then.
        return Ok(());
    }
    let (number, version) = held(db)?;
    if keys.number < number || keys.version < version {
        return Ok(());
    }
    if keys.number > number {
        room::give(db, &keys.admins)?;
    }
    hold(db, keys.number, keys.version)?;
    let before = store::access_list(db)?;
    let after = with_rows(before.clone(), keys);
    if after != before {
        store::replace_access(db, now_ms, &after)?;
        cut::owe_own_report(db)?;
    }
    Ok(())
}
