//! A team removal cutting a key from every log that lists it, and the reports that tell the team
//! object which logs list whom. Both are kept in `outbox` until acknowledged.

use std::collections::HashSet;

use brain_wire::{Cut, Id, Listed, Report, Right, TeamKeys, Wire};

use super::access::live;
use super::{owners, store};
use crate::route::{Route, What};
use crate::sql::{Result, Sql, StoreError, Value};

/// Treats `cut.key` as `Removed` at the head the log has now, or lifts that when `restore` is set.
/// A `Cut` older than one already applied for the key is ignored.
pub fn cut(db: &dyn Sql, now_ms: u64, cut: &Cut) -> Result<()> {
    store::ensure(db)?;
    let applied = applied(db, &cut.key)?;
    if applied.is_some_and(|applied| applied.version >= cut.version) {
        return Ok(());
    }
    // A key already cut stays cut at the head it was first cut at.
    let at = match applied.filter(|applied| !applied.restored && !cut.restore) {
        Some(applied) => applied.head_seq,
        None => reach(db, now_ms, &cut.key)?,
    };
    let args = [
        store::blob(&cut.key),
        store::int(at),
        store::int(cut.version),
        store::int(cut.restore.into()),
        store::int(now_ms),
    ];
    db.exec(
        "INSERT OR REPLACE INTO cut(key, head_seq, version, restored, at) VALUES(?, ?, ?, ?, ?)",
        &args,
    )?;
    let recovers = store::listed(db, &cut.key)?.is_some_and(|l| l.right == Right::Recover);
    if !cut.restore && at > 0 && !recovers {
        store::note_removed(db, now_ms, &cut.key, at)?;
    }
    // The team object's index holds what this log last said.
    if let Some((org, log)) = store::ids(db)?
        && org != log
    {
        owe_report(db, org, log)?;
    }
    Ok(())
}

/// The last entry the list lets `key` read now, which a cut can lower and never raise: a key the
/// list does not hold, one that has ended or a recovery key reaches nothing.
fn reach(db: &dyn Sql, now_ms: u64, key: &[u8; 32]) -> Result<u64> {
    let head = store::state(db)?.map_or(0, |state| state.head.seq);
    let listed = store::listed(db, key)?.filter(|listed| live(listed, now_ms));
    Ok(match listed.map(|listed| listed.right) {
        None | Some(Right::Recover) => 0,
        Some(Right::Removed { until_seq, .. }) => until_seq.min(head),
        Some(_) => head,
    })
}

/// Owes the team object the report of a folder that has just taken the team's rows.
pub(crate) fn owe_own_report(db: &dyn Sql) -> Result<()> {
    match store::ids(db)? {
        Some((org, log)) => owe_report(db, org, log),
        None => Ok(()),
    }
}

/// Owes `log` the team's rows. Only the newest matter, so they replace any unsent; a `Cut`, which
/// is 41 bytes, stays.
pub(crate) fn owe_keys(db: &dyn Sql, log: Id, keys: &TeamKeys) -> Result<()> {
    let sql = "DELETE FROM outbox WHERE dest = ? AND length(body) != 41";
    db.exec(sql, &[store::text(log)])?;
    owe(db, log, keys)
}

/// Owes the team object this log's report. Only the newest matters, so it replaces any unsent.
fn owe_report(db: &dyn Sql, org: Id, log: Id) -> Result<()> {
    let report = report(db, log)?;
    db.exec("DELETE FROM outbox WHERE dest = ?", &[store::text(org)])?;
    owe(db, org, &report)
}

/// The last `Cut` this log applied for a key.
#[derive(Clone, Copy)]
struct Applied {
    head_seq: u64,
    version: u64,
    restored: bool,
}

fn applied(db: &dyn Sql, key: &[u8; 32]) -> Result<Option<Applied>> {
    let sql = "SELECT head_seq, version, restored FROM cut WHERE key = ?";
    let Some(row) = store::first(db, sql, &[store::blob(key)])? else {
        return Ok(None);
    };
    Ok(Some(Applied {
        head_seq: store::as_u64(&row[0])?,
        version: store::as_u64(&row[1])?,
        restored: store::as_u64(&row[2])? != 0,
    }))
}

/// Whether this log holds a cut of `key`.
pub(crate) fn holds(db: &dyn Sql, key: &[u8; 32]) -> Result<bool> {
    Ok(applied(db, key)?.is_some_and(|applied| !applied.restored))
}

/// What a key listed as `listed` may do once a `Cut` it holds is counted. A recovery key is never
/// cut, and a list that ends it earlier than the cut did stands.
pub(crate) fn after_cut(
    db: &dyn Sql,
    key: &[u8; 32],
    listed: Option<Right>,
) -> Result<Option<Right>> {
    if !store::made(db)? {
        return Ok(listed);
    }
    let Some(at) = applied(db, key)?
        .filter(|a| !a.restored)
        .map(|a| a.head_seq)
    else {
        return Ok(listed);
    };
    Ok(Some(match listed {
        None if at == 0 => return Ok(None),
        Some(Right::Recover) => Right::Recover,
        Some(right @ Right::Removed { until_seq, .. }) if until_seq <= at => right,
        _ => Right::Removed {
            until_seq: at,
            hash: store::hash_at(db, at)?,
        },
    }))
}

/// What a commit owes, written in its transaction: on the team log the cuts and uncuts its new
/// list makes, and on every log the report of its head and readers. `before` is the list the
/// commit replaced, none when it wrote none.
pub(crate) fn committed(
    db: &dyn Sql,
    now_ms: u64,
    route: &Route,
    before: Option<&[Listed]>,
) -> Result<()> {
    if route.log != route.org {
        return owe_report(db, route.org, route.log);
    }
    if let Some(before) = before {
        team_changed(db, now_ms, route.org, before)?;
        owners::owe_folders(db, before, route.what == What::PostOwners)?;
    }
    let report = report(db, route.log)?;
    take_report(db, &report)
}

fn team_changed(db: &dyn Sql, now_ms: u64, team: Id, before: &[Listed]) -> Result<()> {
    let Some(state) = store::state(db)? else {
        return Ok(());
    };
    for listed in store::access_list(db)? {
        let was = before.iter().find(|b| b.key == listed.key).map(|b| b.right);
        let cut_now = applied(db, &listed.key)?.is_some_and(|a| !a.restored);
        // A key is cut when it turns `Removed`, so a recovery key, once listed so, never is.
        let restore = match listed.right {
            Right::Removed { .. }
                if !cut_now && !matches!(was, Some(Right::Recover | Right::Removed { .. })) =>
            {
                false
            }
            Right::Removed { .. } => continue,
            // An ended key is not listed again, so it stays cut everywhere.
            _ if cut_now && live(&listed, now_ms) => true,
            _ => continue,
        };
        let order = Cut {
            key: listed.key,
            restore,
            version: state.version,
        };
        cut(db, now_ms, &order)?;
        // A cut goes where the key is listed. An uncut goes to every log: one may have dropped
        // the key from its report and still hold the cut.
        let rows = if restore {
            db.exec("SELECT log FROM seen WHERE log != ?", &[store::text(team)])?
        } else {
            let sql = "SELECT log FROM readers WHERE key = ? AND log != ?";
            db.exec(sql, &[store::blob(&listed.key), store::text(team)])?
        };
        for row in rows {
            owe(db, store::as_id(&row[0])?, &order)?;
        }
    }
    Ok(())
}

/// The log's head and every key it lists, with the cuts it holds counted.
fn report(db: &dyn Sql, log: Id) -> Result<Report> {
    let state = store::state(db)?.ok_or_else(|| StoreError("no log to report".into()))?;
    let cuts = db
        .exec("SELECT key FROM cut WHERE restored = 0", &[])?
        .iter()
        .map(|row| store::as_array(&row[0]))
        .collect::<Result<HashSet<_>>>()?;
    let mut readers = store::access_list(db)?;
    for reader in readers.iter_mut().filter(|r| cuts.contains(&r.key)) {
        reader.right = after_cut(db, &reader.key, Some(reader.right))?.unwrap_or(reader.right);
    }
    Ok(Report {
        log,
        head: state.head,
        access_version: state.version,
        readers,
    })
}

fn owe(db: &dyn Sql, dest: Id, body: &impl Wire) -> Result<()> {
    let args = [store::text(dest), Value::Blob(body.to_bytes())];
    // Owed once, however often it is found to be owed.
    db.exec("DELETE FROM outbox WHERE dest = ? AND body = ?", &args)?;
    db.exec("INSERT INTO outbox(dest, body) VALUES(?, ?)", &args)?;
    Ok(())
}

/// The team object taking a log's report: a late older report never lowers a head or restores a
/// reader, and a log that lists a key already cut is owed its `Cut`. A report carries no count of
/// cuts, so two at one version and head are taken in the order they arrive: a log sends one at a
/// time and keeps only its newest unsent.
pub fn take_report(db: &dyn Sql, report: &Report) -> Result<()> {
    store::ensure(db)?;
    let log = store::text(report.log);
    let sql = "SELECT head_seq, head_hash, access_version FROM seen WHERE log = ?";
    let (mut head, mut version) = (report.head, report.access_version);
    let mut newer = true;
    if let Some(row) = store::first(db, sql, std::slice::from_ref(&log))? {
        let (seq, seen) = (store::as_u64(&row[0])?, store::as_u64(&row[2])?);
        newer = (report.access_version, report.head.seq) >= (seen, seq);
        if seq > head.seq {
            head.seq = seq;
            head.hash = store::as_array(&row[1])?;
        }
        version = version.max(seen);
    }
    let args = [
        log.clone(),
        store::int(head.seq),
        store::blob(&head.hash),
        store::int(version),
    ];
    db.exec(
        "INSERT OR REPLACE INTO seen(log, head_seq, head_hash, access_version) VALUES(?, ?, ?, ?)",
        &args,
    )?;
    if newer {
        db.exec(
            "DELETE FROM readers WHERE log = ?",
            std::slice::from_ref(&log),
        )?;
        for reader in &report.readers {
            let not_after = reader.not_after.map_or(Value::Null, store::int);
            let args = [
                log.clone(),
                store::blob(&reader.key),
                store::blob(&reader.right.to_bytes()),
                not_after,
            ];
            db.exec(
                "INSERT OR REPLACE INTO readers(log, key, rights, not_after) VALUES(?, ?, ?, ?)",
                &args,
            )?;
        }
    }
    if newer {
        owners::owe_if_other(db, report.log, &report.readers)?;
    }
    // A late, older report says nothing new of who is listed.
    for reader in report.readers.iter().filter(|_| newer) {
        if matches!(reader.right, Right::Removed { .. } | Right::Recover) {
            continue;
        }
        let Some(cut) = applied(db, &reader.key)?.filter(|a| !a.restored) else {
            continue;
        };
        let order = Cut {
            key: reader.key,
            restore: false,
            version: cut.version,
        };
        owe(db, report.log, &order)?;
    }
    Ok(())
}

/// What the team object owes a folder log, taken there: a `Cut` or a `TeamKeys`. The two never have
/// one length, 41 bytes against 52 and more, so no body reads as both.
pub fn take_order(db: &dyn Sql, now_ms: u64, body: &[u8]) -> Result<()> {
    if let Ok(order) = Cut::from_bytes(body) {
        return cut(db, now_ms, &order);
    }
    let keys = TeamKeys::from_bytes(body)
        .map_err(|_| StoreError("neither a cut nor the team's keys".into()))?;
    owners::take_keys(db, now_ms, &keys)
}

/// What is owed and unacknowledged: `(id, destination log, body)`.
pub fn pending(db: &dyn Sql) -> Result<Vec<(u64, Id, Vec<u8>)>> {
    if !store::made(db)? {
        return Ok(Vec::new());
    }
    let sql = "SELECT id, dest, body FROM outbox ORDER BY id";
    db.exec(sql, &[])?
        .iter()
        .map(|row| {
            let body = store::as_bytes(&row[2])?.to_vec();
            Ok((store::as_u64(&row[0])?, store::as_id(&row[1])?, body))
        })
        .collect()
}

/// The destination took the outbox row `id`.
pub fn acked(db: &dyn Sql, id: u64) -> Result<()> {
    if !store::made(db)? {
        return Ok(());
    }
    db.exec("DELETE FROM outbox WHERE id = ?", &[store::int(id)])?;
    Ok(())
}
