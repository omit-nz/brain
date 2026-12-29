//! A team removal cutting a key from every log that lists it, and the reports that tell the team
//! object which logs list whom. Both are kept in `outbox` until acknowledged.

use std::collections::{HashMap, HashSet};

use brain_wire::{Cut, Id, Listed, Report, Right, Wire};

use super::access::{is_member, live};
use super::store::{self, Hashes};
use crate::route::Route;
use crate::sql::{Result, Sql, StoreError, Value};

/// Treats `cut.key` as `Removed` at the head the log has now, or lifts that when `restore` is set.
/// A `Cut` older than one already applied for the key is ignored. It makes several writes, so the
/// caller runs it in one transaction and rolls that back on an error.
pub fn cut(db: &dyn Sql, now_ms: u64, cut: &Cut) -> Result<()> {
    store::ensure(db)?;
    let applied = applied(db, &cut.key)?;
    if applied.is_some_and(|applied| applied.version >= cut.version) {
        return Ok(());
    }
    // A key already cut stays cut at the head it was first cut at.
    let at = match applied.filter(|applied| !applied.restored && !cut.restore) {
        Some(applied) => applied.head_seq,
        None => reach(db, now_ms, cut)?,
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
    // A member listed while its cut was on the way reads nothing, and was still taken out.
    let listed = store::listed(db, &cut.key)?;
    let recovers = listed.as_ref().is_some_and(|l| l.right == Right::Recover);
    let member = listed.is_some_and(|l| live(&l, now_ms) && is_member(Some(&l.right)));
    if !cut.restore && !recovers && (at > 0 || member) {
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

/// The last entry the list lets the cut key read now, which a cut can lower and never raise: a key
/// the list does not hold, one that has ended, a recovery key, or one the team did not know to be
/// listed here when it left reaches nothing.
fn reach(db: &dyn Sql, now_ms: u64, cut: &Cut) -> Result<u64> {
    let head = store::state(db)?.map_or(0, |state| state.head.seq);
    let listed = store::listed(db, &cut.key)?.filter(|listed| live(listed, now_ms));
    Ok(match listed.map(|listed| listed.right) {
        None | Some(Right::Recover) => 0,
        Some(Right::Removed { until_seq, .. }) => until_seq.min(head),
        Some(_) if !cut.held => 0,
        Some(_) => head,
    })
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

/// What a key listed as `listed` may do once a `Cut` it holds is counted. A cut leaves a recovery
/// row as it is, and a list that ends a key earlier than the cut did stands.
pub(crate) fn after_cut(
    db: &dyn Sql,
    key: &[u8; 32],
    listed: Option<Right>,
    hashes: &mut Hashes,
) -> Result<Option<Right>> {
    if !store::made(db)? {
        return Ok(listed);
    }
    let Some(until_seq) = cut_to(db, key, listed.as_ref())? else {
        return Ok(listed);
    };
    let hash = hashes.at(until_seq, || store::hash_at(db, until_seq))?;
    Ok(Some(Right::Removed { until_seq, hash }))
}

/// The last entry a cut leaves `key` listed as `listed`, none where no cut lowers what that says.
fn cut_to(db: &dyn Sql, key: &[u8; 32], listed: Option<&Right>) -> Result<Option<u64>> {
    let applied = applied(db, key)?.filter(|a| !a.restored);
    Ok(applied.map(|a| a.head_seq).filter(|at| lowers(*at, listed)))
}

/// Whether a cut at `at` lowers what a key listed as `listed` may read.
fn lowers(at: u64, listed: Option<&Right>) -> bool {
    match listed {
        None => at > 0,
        Some(Right::Recover) => false,
        Some(Right::Removed { until_seq, .. }) => *until_seq > at,
        Some(_) => true,
    }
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
    // A cut key still reads up to its cut, so it learns of its removal, but once its row goes, for
    // another or for none, no further than that row let it: only the team gives back what a cut
    // or a folder took. One listed to recover read nothing, and one whose row had an end keeps
    // nothing, also where its new row says it was removed.
    for row in before.into_iter().flatten() {
        let least = match row.right {
            _ if row.not_after.is_some() => 0,
            Right::Removed { until_seq, .. } => until_seq,
            Right::Recover => 0,
            _ => continue,
        };
        if store::listed(db, &row.key)?.as_ref() != Some(row) {
            let sql = "UPDATE cut SET head_seq = min(head_seq, ?) WHERE key = ? AND restored = 0";
            db.exec(sql, &[store::int(least), store::blob(&row.key)])?;
        }
    }
    if let Some(before) = before {
        if route.log == route.org {
            team_changed(db, now_ms, route.org, before)?;
        }
        note_listed_since(db, now_ms)?;
    }
    if route.log != route.org {
        return owe_report(db, route.org, route.log);
    }
    let report = report(db, route.log)?;
    take_report(db, &report)
}

/// Records each key the new list says something of though its cut is here, as removed where it is
/// refused: it reads no further than the cut, whatever its row, and an owner sees that.
fn note_listed_since(db: &dyn Sql, now_ms: u64) -> Result<()> {
    for row in db.exec("SELECT key, head_seq FROM cut WHERE restored = 0", &[])? {
        let (key, at) = (store::as_array(&row[0])?, store::as_u64(&row[1])?);
        let listed = store::listed(db, &key)?;
        if listed.as_ref().is_some_and(|listed| !live(listed, now_ms)) {
            continue;
        }
        if lowers(at, listed.as_ref().map(|l| &l.right)) {
            store::note_removed(db, now_ms, &key, at)?;
        }
    }
    Ok(())
}

fn team_changed(db: &dyn Sql, now_ms: u64, team: Id, before: &[Listed]) -> Result<()> {
    let Some(state) = store::state(db)? else {
        return Ok(());
    };
    let mut keys: HashMap<_, _> = before.iter().map(|row| (row.key, None)).collect();
    for row in store::access_list(db)? {
        keys.insert(row.key, Some(row.right));
    }
    // The outbox keeps one order, whatever a map does.
    let mut keys: Vec<_> = keys.into_iter().collect();
    keys.sort_by_key(|(key, _)| *key);
    for (key, right) in keys {
        // A key is cut while it is not a member, however it stopped being one, and only then.
        let restore = is_member(right.as_ref());
        let cut_now = applied(db, &key)?.is_some_and(|a| !a.restored);
        if restore != cut_now {
            continue;
        }
        let mut order = Cut {
            key,
            restore,
            version: state.version,
            held: true,
        };
        cut(db, now_ms, &order)?;
        // To every log seen, listed there or not: one that lists a removed key later has its cut by
        // then, and one that dropped a restored key may still hold it. A log made later is owed its
        // cut when it first reports.
        let rows = db.exec("SELECT log FROM seen WHERE log != ?", &[store::text(team)])?;
        for row in rows {
            order.held = holds_member(db, now_ms, &row[0], &key)?;
            owe(db, store::as_id(&row[0])?, &order)?;
        }
    }
    Ok(())
}

/// Whether the last report of `log` listed `key` as one that reads on. A row past its end date no
/// longer did.
fn holds_member(db: &dyn Sql, now_ms: u64, log: &Value, key: &[u8; 32]) -> Result<bool> {
    let sql = "SELECT rights FROM readers WHERE log = ? AND key = ? \
               AND (not_after IS NULL OR not_after > ?)";
    let row = store::first(
        db,
        sql,
        &[log.clone(), store::blob(key), store::int(now_ms)],
    )?;
    let right = row.map(|row| store::read::<Right>(&row[0])).transpose()?;
    Ok(is_member(right.as_ref()))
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
    let mut hashes = Hashes::default();
    for reader in readers.iter_mut().filter(|r| cuts.contains(&r.key)) {
        let right = after_cut(db, &reader.key, Some(reader.right), &mut hashes)?;
        reader.right = right.unwrap_or(reader.right);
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
/// reader, and a log heard of for the first time is owed every `Cut` in force. A report carries no
/// count of cuts, so two at one version and head are taken in the order they arrive: a log sends
/// one at a time and keeps only its newest unsent. The caller runs it in one transaction, as it
/// does `cut`.
pub fn take_report(db: &dyn Sql, report: &Report) -> Result<()> {
    store::ensure(db)?;
    let log = store::text(report.log);
    let sql = "SELECT head_seq, head_hash, access_version FROM seen WHERE log = ?";
    let (mut head, mut version) = (report.head, report.access_version);
    let seen = store::first(db, sql, std::slice::from_ref(&log))?;
    let first = seen.is_none();
    let mut newer = true;
    if let Some(row) = seen {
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
    // A log seen before was sent each cut as it was made.
    if first && store::ids(db)?.is_some_and(|(team, _)| team != report.log) {
        for row in db.exec("SELECT key, version FROM cut WHERE restored = 0", &[])? {
            let order = Cut {
                key: store::as_array(&row[0])?,
                restore: false,
                version: store::as_u64(&row[1])?,
                held: false,
            };
            owe(db, report.log, &order)?;
        }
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
