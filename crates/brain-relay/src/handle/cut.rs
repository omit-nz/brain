//! A team removal cutting a key from every log that lists it, and the reports that tell the team
//! object which logs list whom. Both are kept in `outbox` until acknowledged.

use brain_wire::{Cut, Id, Listed, Report, Right, Wire};

use super::store;
use crate::route::Route;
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
        None => store::state(db)?.map_or(0, |state| state.head.seq),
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
    if !cut.restore {
        store::note_removed(db, now_ms, &cut.key, at)?;
    }
    Ok(())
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
        Some(Right::Recover) => Right::Recover,
        Some(right @ Right::Removed { until_seq, .. }) if until_seq <= at => right,
        _ => Right::Removed {
            until_seq: at,
            hash: store::hash_at(db, at)?,
        },
    }))
}

/// What a commit owes, written in its transaction: on the team log the cuts and uncuts its new
/// list makes, and on every log the report of its head and readers.
pub(crate) fn committed(db: &dyn Sql, now_ms: u64, route: &Route, before: &[Listed]) -> Result<()> {
    let team = route.log == route.org;
    if team {
        team_changed(db, now_ms, route.org, before)?;
    }
    let report = report(db, route.log)?;
    if team {
        take_report(db, &report)
    } else {
        owe(db, route.org, &report)
    }
}

fn team_changed(db: &dyn Sql, now_ms: u64, team: Id, before: &[Listed]) -> Result<()> {
    let Some(state) = store::state(db)? else {
        return Ok(());
    };
    for listed in store::access_list(db)? {
        let was = before.iter().find(|b| b.key == listed.key).map(|b| b.right);
        let cut_now = applied(db, &listed.key)?.is_some_and(|a| !a.restored);
        let restore = match listed.right {
            Right::Removed { .. } if !cut_now && was != Some(Right::Recover) => false,
            Right::Removed { .. } => continue,
            _ if cut_now => true,
            _ => continue,
        };
        let order = Cut {
            key: listed.key,
            restore,
            version: state.version,
        };
        cut(db, now_ms, &order)?;
        let sql = "SELECT log FROM readers WHERE key = ? AND log != ?";
        for row in db.exec(sql, &[store::blob(&listed.key), store::text(team)])? {
            owe(db, store::as_id(&row[0])?, &order)?;
        }
    }
    Ok(())
}

/// The log's head and every key it lets read, with the cuts it holds counted. A key a stale write
/// left out of the list is still reported, so an uncut can find this log.
fn report(db: &dyn Sql, log: Id) -> Result<Report> {
    let state = store::state(db)?.ok_or_else(|| StoreError("no log to report".into()))?;
    let mut readers = store::access_list(db)?;
    for reader in &mut readers {
        reader.right = after_cut(db, &reader.key, Some(reader.right))?.unwrap_or(reader.right);
    }
    for row in db.exec("SELECT key FROM cut WHERE restored = 0", &[])? {
        let key = store::as_array(&row[0])?;
        if readers.iter().any(|reader| reader.key == key) {
            continue;
        }
        if let Some(right) = after_cut(db, &key, None)? {
            readers.push(Listed {
                key,
                right,
                not_after: None,
            });
        }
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
    db.exec("INSERT INTO outbox(dest, body) VALUES(?, ?)", &args)?;
    Ok(())
}

/// The team object taking a log's report: a late older report never lowers a head or restores a
/// reader, and a log that lists a key already cut is owed its `Cut`.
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
    for reader in &report.readers {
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
