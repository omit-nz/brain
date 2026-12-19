//! The tables of one log object, and how their values are read and written. Every id is its 32
//! hex TEXT; keys, hashes and encoded records are BLOBs.

use brain_wire::{Listed, Right, Wire};

use crate::sql::{Result, Row, Sql, StoreError, Value};

/// The largest integer a Durable Object binds without loss.
pub(crate) const MOST_INTEGER: u64 = (1 << 53) - 1;

const TABLES: [&str; 11] = [
    "CREATE TABLE IF NOT EXISTS log(one INTEGER PRIMARY KEY CHECK(one = 1), id TEXT NOT NULL, \
     epoch INTEGER NOT NULL, access_version INTEGER NOT NULL, head_seq INTEGER NOT NULL, \
     head_hash BLOB NOT NULL)",
    "CREATE TABLE IF NOT EXISTS entries(seq INTEGER PRIMARY KEY, bytes BLOB NOT NULL)",
    "CREATE TABLE IF NOT EXISTS access(key BLOB PRIMARY KEY, rights BLOB NOT NULL, \
     not_after INTEGER)",
    "CREATE TABLE IF NOT EXISTS blobs(id BLOB PRIMARY KEY)",
    "CREATE TABLE IF NOT EXISTS nonces(nonce BLOB PRIMARY KEY, at INTEGER NOT NULL)",
    "CREATE TABLE IF NOT EXISTS removed(key BLOB NOT NULL, until_seq INTEGER NOT NULL, at INTEGER NOT NULL, \
     PRIMARY KEY(key, until_seq))",
    "CREATE TABLE IF NOT EXISTS refused(key BLOB NOT NULL, until_seq INTEGER NOT NULL, at INTEGER NOT NULL, \
     PRIMARY KEY(key, until_seq))",
    "CREATE TABLE IF NOT EXISTS cut(key BLOB PRIMARY KEY, head_seq INTEGER NOT NULL, \
     version INTEGER NOT NULL, restored INTEGER NOT NULL, at INTEGER NOT NULL)",
    "CREATE TABLE IF NOT EXISTS outbox(id INTEGER PRIMARY KEY AUTOINCREMENT, \
     dest TEXT NOT NULL, body BLOB NOT NULL)",
    "CREATE TABLE IF NOT EXISTS seen(log TEXT NOT NULL PRIMARY KEY, head_seq INTEGER NOT NULL, \
     head_hash BLOB NOT NULL, access_version INTEGER NOT NULL)",
    "CREATE TABLE IF NOT EXISTS readers(log TEXT NOT NULL, key BLOB NOT NULL, rights BLOB NOT NULL, \
     not_after INTEGER, PRIMARY KEY(log, key))",
];

/// Whether this object has its tables. Only a write that was allowed makes them, so a refused
/// request leaves nothing behind.
pub(crate) fn made(db: &dyn Sql) -> Result<bool> {
    let sql = "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'log'";
    Ok(first(db, sql, &[])?.is_some())
}

/// Makes the tables, before a write.
pub(crate) fn ensure(db: &dyn Sql) -> Result<()> {
    if made(db)? {
        return Ok(());
    }
    for table in TABLES {
        db.exec(table, &[])?;
    }
    Ok(())
}

/// A bound no stored number passes: what a client sends to be stored is refused above
/// `MOST_INTEGER` before it gets here, so only a query's bound is ever capped.
pub(crate) fn int(n: u64) -> Value {
    Value::Integer(i64::try_from(n.min(MOST_INTEGER)).unwrap_or(i64::MAX))
}

pub(crate) fn blob(bytes: &[u8]) -> Value {
    Value::Blob(bytes.to_vec())
}

fn corrupt() -> StoreError {
    StoreError("a row does not read back".into())
}

pub(crate) fn as_u64(value: &Value) -> Result<u64> {
    match value {
        Value::Integer(n) => u64::try_from(*n).map_err(|_| corrupt()),
        _ => Err(corrupt()),
    }
}

pub(crate) fn as_bytes(value: &Value) -> Result<&[u8]> {
    match value {
        Value::Blob(bytes) => Ok(bytes),
        _ => Err(corrupt()),
    }
}

pub(crate) fn as_array(value: &Value) -> Result<[u8; 32]> {
    as_bytes(value)?.try_into().map_err(|_| corrupt())
}

pub(crate) fn read<T: Wire>(value: &Value) -> Result<T> {
    T::from_bytes(as_bytes(value)?).map_err(|_| corrupt())
}

pub(crate) fn first(db: &dyn Sql, sql: &str, args: &[Value]) -> Result<Option<Row>> {
    Ok(db.exec(sql, args)?.into_iter().next())
}

/// The access list's version and the log's epoch, once its first commit has made it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct State {
    pub epoch: u32,
    pub version: u64,
}

pub(crate) fn state(db: &dyn Sql) -> Result<Option<State>> {
    if !made(db)? {
        return Ok(None);
    }
    let sql = "SELECT epoch, access_version FROM log";
    let Some(row) = first(db, sql, &[])? else {
        return Ok(None);
    };
    Ok(Some(State {
        epoch: u32::try_from(as_u64(&row[0])?).map_err(|_| corrupt())?,
        version: as_u64(&row[1])?,
    }))
}

fn listed_row(row: &Row) -> Result<Listed> {
    Ok(Listed {
        key: as_array(&row[0])?,
        right: read::<Right>(&row[1])?,
        not_after: match &row[2] {
            Value::Null => None,
            value => Some(as_u64(value)?),
        },
    })
}

/// The access list as it was last written, by key.
pub(crate) fn access_list(db: &dyn Sql) -> Result<Vec<Listed>> {
    let sql = "SELECT key, rights, not_after FROM access ORDER BY key";
    db.exec(sql, &[])?.iter().map(listed_row).collect()
}

pub(crate) fn listed(db: &dyn Sql, key: &[u8; 32]) -> Result<Option<Listed>> {
    if !made(db)? {
        return Ok(None);
    }
    let sql = "SELECT key, rights, not_after FROM access WHERE key = ?";
    first(db, sql, &[blob(key)])?
        .as_ref()
        .map(listed_row)
        .transpose()
}
