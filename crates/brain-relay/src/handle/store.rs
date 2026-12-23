//! The tables of one log object, and how their values are read and written. Every id is its 32
//! hex TEXT; keys, hashes and encoded records are BLOBs.

use brain_wire::{Entry, Head, Id, Listed, Right, Wire};

use sha2::{Digest, Sha256};

use crate::sql::{Result, Row, Sql, StoreError, Value};

/// The largest integer a Durable Object binds without loss.
pub(crate) const MOST_INTEGER: u64 = (1 << 53) - 1;

/// What an object is made of, each text as SQLite keeps it. `made` brings a change here to objects
/// already made. A new table, index or constraint needs no more; a new column, or any change to a
/// table with a counter, which a table made again starts over, needs its own step in `migrate`.
const TABLES: [&str; 27] = [
    "CREATE TABLE log(one INTEGER PRIMARY KEY CHECK(one = 1), org TEXT NOT NULL, id TEXT NOT NULL, \
     epoch INTEGER NOT NULL, access_version INTEGER NOT NULL, head_seq INTEGER NOT NULL, \
     head_hash BLOB NOT NULL)",
    "CREATE TABLE entries(seq INTEGER PRIMARY KEY, bytes BLOB NOT NULL)",
    "CREATE TABLE access(key BLOB PRIMARY KEY, rights BLOB NOT NULL, \
     not_after INTEGER)",
    "CREATE TABLE blobs(id BLOB PRIMARY KEY)",
    "CREATE TABLE nonces(nonce BLOB PRIMARY KEY, at INTEGER NOT NULL)",
    "CREATE TABLE removed(key BLOB NOT NULL, until_seq INTEGER NOT NULL, at INTEGER NOT NULL, \
     PRIMARY KEY(key, until_seq))",
    "CREATE TABLE refused(key BLOB NOT NULL, until_seq INTEGER NOT NULL, at INTEGER NOT NULL, \
     PRIMARY KEY(key, until_seq))",
    // One receipt a removed key: a second replaces the first.
    "CREATE TABLE receipts(key BLOB PRIMARY KEY, arrived INTEGER NOT NULL, body BLOB NOT NULL)",
    "CREATE TABLE cut(key BLOB PRIMARY KEY, head_seq INTEGER NOT NULL, \
     version INTEGER NOT NULL, restored INTEGER NOT NULL, at INTEGER NOT NULL)",
    "CREATE TABLE outbox(id INTEGER PRIMARY KEY AUTOINCREMENT, \
     dest TEXT NOT NULL, body BLOB NOT NULL)",
    "CREATE TABLE seen(log TEXT NOT NULL PRIMARY KEY, head_seq INTEGER NOT NULL, \
     head_hash BLOB NOT NULL, access_version INTEGER NOT NULL)",
    "CREATE TABLE readers(log TEXT NOT NULL, key BLOB NOT NULL, rights BLOB NOT NULL, \
     not_after INTEGER, PRIMARY KEY(log, key))",
    "CREATE INDEX readers_key ON readers(key)",
    "CREATE TABLE joins(n INTEGER PRIMARY KEY AUTOINCREMENT, key BLOB NOT NULL, \
     request BLOB NOT NULL, opened_ms INTEGER NOT NULL, expires_ms INTEGER NOT NULL, \
     refused INTEGER NOT NULL, challenged BLOB, reveal BLOB, welcome BLOB, done BLOB)",
    "CREATE TABLE owners(one INTEGER PRIMARY KEY CHECK(one = 1), number INTEGER NOT NULL, \
     version INTEGER NOT NULL)",
    "CREATE TABLE lowered(key BLOB PRIMARY KEY)",
    // The one recovery that waits, on the team log.
    "CREATE TABLE recovery(one INTEGER PRIMARY KEY CHECK(one = 1), started INTEGER NOT NULL)",
    // When each commit that changed the access list came. Its entries are counted, and it is not.
    "CREATE TABLE arrivals(first INTEGER PRIMARY KEY, last INTEGER NOT NULL, \
     at_ms INTEGER NOT NULL)",
    "CREATE TABLE spent(key BLOB PRIMARY KEY, day INTEGER NOT NULL, bytes INTEGER NOT NULL)",
    "CREATE TABLE room(key BLOB PRIMARY KEY, until INTEGER NOT NULL)",
    // Kept as rows are written, so a write need not read them all. After the tables it counts,
    // and before the triggers that count for it.
    "CREATE TABLE size(one INTEGER PRIMARY KEY CHECK(one = 1), bytes INTEGER NOT NULL)",
    "CREATE TRIGGER size_entries AFTER INSERT ON entries BEGIN \
     UPDATE size SET bytes = bytes + length(NEW.bytes); END",
    "CREATE TRIGGER size_blobs AFTER INSERT ON blobs BEGIN \
     UPDATE size SET bytes = bytes + 100; END",
    "CREATE TRIGGER size_removed AFTER INSERT ON removed BEGIN \
     UPDATE size SET bytes = bytes + 100; END",
    "CREATE TRIGGER size_cut AFTER INSERT ON cut BEGIN \
     UPDATE size SET bytes = bytes + 100; END",
    "CREATE TRIGGER size_receipts AFTER INSERT ON receipts BEGIN \
     UPDATE size SET bytes = bytes + length(NEW.body); END",
    "CREATE TRIGGER size_receipts_gone AFTER DELETE ON receipts BEGIN \
     UPDATE size SET bytes = bytes - length(OLD.body); END",
];

/// Whether this object has its tables, which an older relay's object is first given as they are
/// now. Everything that reads or writes one asks this first. Only a write that was allowed makes
/// the tables, so a refused request leaves nothing behind.
pub(crate) fn made(db: &dyn Sql) -> Result<bool> {
    let held = db.exec("SELECT name, sql FROM sqlite_master", &[])?;
    if !held.iter().any(|row| row[0] == Value::Text("log".into())) {
        return Ok(false);
    }
    let holds = |sql: &str| held.iter().any(|row| row[1] == Value::Text(sql.into()));
    if !TABLES.iter().all(|sql| holds(sql)) {
        migrate(db)?;
    }
    Ok(true)
}

/// Makes the tables, before a write.
pub(crate) fn ensure(db: &dyn Sql) -> Result<()> {
    if made(db)? {
        return Ok(());
    }
    for sql in TABLES {
        make(db, sql)?;
    }
    Ok(())
}

/// Makes one table, index or trigger. `size` and `arrivals` start with
/// what an older object holds already.
fn make(db: &dyn Sql, sql: &str) -> Result<()> {
    db.exec(sql, &[])?;
    if sql.starts_with("CREATE TABLE size(") {
        let count = "INSERT INTO size(one, bytes) SELECT 1, \
                     (SELECT coalesce(sum(length(bytes)), 0) FROM entries) \
                     + (SELECT coalesce(sum(length(body)), 0) FROM receipts) \
                     + 100 * ((SELECT count(*) FROM blobs) + (SELECT count(*) FROM removed) \
                     + (SELECT count(*) FROM cut))";
        db.exec(count, &[])?;
    }
    // What an older relay took came before any time that is kept.
    if sql.starts_with("CREATE TABLE arrivals(") {
        let older = "INSERT INTO arrivals(first, last, at_ms) \
                     SELECT 1, head_seq, 0 FROM log WHERE head_seq > 0";
        db.exec(older, &[])?;
    }
    Ok(())
}

/// Brings an object an older relay made to `TABLES`, in the caller's transaction. The object says
/// itself what it lacks, since no relay wrote down which one made it. A table whose text differs
/// is made again with its rows, which is how SQLite changes a constraint.
fn migrate(db: &dyn Sql) -> Result<()> {
    for sql in TABLES {
        let name = sql.split([' ', '(']).nth(2).unwrap_or_default();
        let held = "SELECT sql FROM sqlite_master WHERE name = ?";
        match first(db, held, &[Value::Text(name.into())])? {
            None => make(db, sql)?,
            Some(row) if row[0] == Value::Text(sql.into()) => {}
            Some(_) => {
                db.exec(&format!("ALTER TABLE {name} RENAME TO older"), &[])?;
                db.exec(sql, &[])?;
                if name == "log" {
                    // The one column added since the first relay.
                    let copy = "INSERT INTO log SELECT one, ?, id, epoch, access_version, \
                                head_seq, head_hash FROM older";
                    db.exec(copy, &[first_org(db)?])?;
                } else {
                    db.exec(&format!("INSERT INTO {name} SELECT * FROM older"), &[])?;
                }
                db.exec("DROP TABLE older", &[])?;
            }
        }
    }
    Ok(())
}

/// The organisation the first entry names. A log with a row and no entry gives null, which `log`
/// refuses: no Worker was ever built from a relay that kept no organisation, so none is stored.
fn first_org(db: &dyn Sql) -> Result<Value> {
    let sql = "SELECT bytes FROM entries ORDER BY seq LIMIT 1";
    let Some(row) = first(db, sql, &[])? else {
        return Ok(Value::Null);
    };
    Ok(text(read::<Entry>(&row[0])?.org))
}

/// A bound no stored number passes: what a client sends to be stored is refused above
/// `MOST_INTEGER` before it gets here, so only a query's bound is ever capped.
pub(crate) fn int(n: u64) -> Value {
    Value::Integer(i64::try_from(n.min(MOST_INTEGER)).unwrap_or(i64::MAX))
}

pub(crate) fn blob(bytes: &[u8]) -> Value {
    Value::Blob(bytes.to_vec())
}

pub(crate) fn text(id: Id) -> Value {
    Value::Text(id.hex())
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

/// The hash of the entry at `seq`; zeros for none.
pub(crate) fn hash_at(db: &dyn Sql, seq: u64) -> Result<[u8; 32]> {
    if !made(db)? {
        return Ok([0; 32]);
    }
    let sql = "SELECT bytes FROM entries WHERE seq = ?";
    Ok(match first(db, sql, &[int(seq)])? {
        Some(row) => Sha256::digest(as_bytes(&row[0])?).into(),
        None => [0; 32],
    })
}

/// Where the log is. It is made by its first commit.
#[derive(Debug, Clone, Copy)]
pub(crate) struct State {
    pub epoch: u32,
    pub version: u64,
    pub head: Head,
}

pub(crate) fn state(db: &dyn Sql) -> Result<Option<State>> {
    if !made(db)? {
        return Ok(None);
    }
    let sql = "SELECT epoch, access_version, head_seq, head_hash FROM log";
    let Some(row) = first(db, sql, &[])? else {
        return Ok(None);
    };
    Ok(Some(State {
        epoch: u32::try_from(as_u64(&row[0])?).map_err(|_| corrupt())?,
        version: as_u64(&row[1])?,
        head: Head {
            seq: as_u64(&row[2])?,
            hash: as_array(&row[3])?,
        },
    }))
}

pub(crate) fn set_state(db: &dyn Sql, org: Id, id: Id, state: &State) -> Result<()> {
    let args = [
        text(org),
        text(id),
        int(state.epoch.into()),
        int(state.version),
        int(state.head.seq),
        blob(&state.head.hash),
    ];
    db.exec(
        "INSERT OR REPLACE INTO log(one, org, id, epoch, access_version, head_seq, head_hash) \
         VALUES(1, ?, ?, ?, ?, ?, ?)",
        &args,
    )?;
    Ok(())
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

pub(crate) fn replace_access(db: &dyn Sql, now_ms: u64, keys: &[Listed]) -> Result<()> {
    db.exec("DELETE FROM access", &[])?;
    for listed in keys {
        let not_after = listed.not_after.map_or(Value::Null, int);
        let args = [blob(&listed.key), blob(&listed.right.to_bytes()), not_after];
        db.exec(
            "INSERT INTO access(key, rights, not_after) VALUES(?, ?, ?)",
            &args,
        )?;
        if let Right::Removed { until_seq, .. } = listed.right {
            note_removed(db, now_ms, &listed.key, until_seq)?;
        }
    }
    Ok(())
}

/// Records when a key was first made `Removed` at `until_seq`.
pub(crate) fn note_removed(
    db: &dyn Sql,
    now_ms: u64,
    key: &[u8; 32],
    until_seq: u64,
) -> Result<()> {
    let args = [blob(key), int(until_seq), int(now_ms)];
    db.exec(
        "INSERT OR IGNORE INTO removed(key, until_seq, at) VALUES(?, ?, ?)",
        &args,
    )?;
    Ok(())
}

pub(crate) fn as_id(value: &Value) -> Result<Id> {
    match value {
        Value::Text(text) => Id::parse(text).map_err(|_| corrupt()),
        _ => Err(corrupt()),
    }
}

/// This object's organisation and log, once it is made.
pub(crate) fn ids(db: &dyn Sql) -> Result<Option<(Id, Id)>> {
    if !made(db)? {
        return Ok(None);
    }
    let row = first(db, "SELECT org, id FROM log", &[])?;
    row.map(|row| Ok((as_id(&row[0])?, as_id(&row[1])?)))
        .transpose()
}
