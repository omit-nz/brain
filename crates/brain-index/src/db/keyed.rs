//! The keyed opener: a database SQLCipher encrypts under a key held in no file.

use std::fmt::Write;
use std::path::Path;

use anyhow::{Context, anyhow};
use rusqlite::Connection;
use zeroize::Zeroizing;

use super::{Durability, Migrations, connect, settle};

/// The length of a raw key, in bytes.
const KEY_BYTES: usize = 32;

/// `open`, for a database encrypted under `key`, 32 random bytes. Its durability is `Normal`, so
/// no migration copy is ever written: a copy would keep what a delete in the store never reaches.
pub fn open_keyed(path: &Path, migrations: &Migrations, key: &[u8]) -> anyhow::Result<Connection> {
    let conn = connect(path)?;
    unlock(&conn, key).with_context(|| format!("unlocking {}", path.display()))?;
    settle(conn, path, migrations, Durability::Normal)
}

/// Gives `conn` its key, before any other statement, and reads the database with it: SQLCipher
/// takes any key without complaint and refuses a wrong one only at the first read.
fn unlock(conn: &Connection, key: &[u8]) -> anyhow::Result<()> {
    anyhow::ensure!(
        key.len() == KEY_BYTES,
        "a key is {KEY_BYTES} bytes, not {}",
        key.len()
    );
    // The `x'..'` form is the key itself, so no key is derived from it on every open. Built in one
    // allocation that is zeroed when dropped.
    let start = "PRAGMA key = \"x'";
    let end = "'\"";
    let mut sql = Zeroizing::new(String::with_capacity(
        start.len() + 2 * KEY_BYTES + end.len(),
    ));
    sql.push_str(start);
    for byte in key {
        write!(sql, "{byte:02x}")?;
    }
    sql.push_str(end);
    // SQLite's error can quote the statement, which holds the key, so it is not passed on.
    conn.execute_batch(&sql)
        .map_err(|_| anyhow!("SQLite refused the key"))?;
    conn.query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(()))
        .context("the key does not open it")
}
