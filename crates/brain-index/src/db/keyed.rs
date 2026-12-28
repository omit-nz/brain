//! The keyed opener: a database SQLCipher encrypts under a key held in no file.

use std::fmt::Write;
use std::path::Path;

use anyhow::{Context, anyhow};
use rusqlite::{Connection, ErrorCode};
use zeroize::Zeroizing;

use super::{Durability, Migrations, connect, open_file, settle};

/// The length of a raw key, in bytes.
const KEY_BYTES: usize = 32;

/// `open`, for a database encrypted under `key`, 32 random bytes. Its durability is `Normal`, so
/// no migration copy is ever written: a copy would keep what a delete in the store never reaches.
pub fn open_keyed(path: &Path, migrations: &Migrations, key: &[u8]) -> anyhow::Result<Connection> {
    anyhow::ensure!(
        key.len() == KEY_BYTES,
        "a key is {KEY_BYTES} bytes, not {}",
        key.len()
    );
    let conn = connect(path, open_file)?;
    unlock(&conn, key).with_context(|| format!("unlocking {}", path.display()))?;
    settle(conn, path, migrations, Durability::Normal)
}

/// Gives `conn` its key, before any other statement, and reads the database with it: SQLCipher
/// takes any key without complaint and refuses a wrong one only at the first read.
fn unlock(conn: &Connection, key: &[u8]) -> anyhow::Result<()> {
    // Without SQLCipher `PRAGMA key` does nothing, and the file would be written in plain text.
    conn.query_row("PRAGMA cipher_version", [], |_| Ok(()))
        .context("this build has no SQLCipher")?;
    // The `x'..'` form is the key itself, so no key is derived from it on every open. This buffer
    // is one allocation, zeroed when dropped; the copies rusqlite and SQLite make of the
    // statement are not.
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
        .map_err(|e| match e.sqlite_error_code() {
            Some(ErrorCode::NotADatabase) => {
                anyhow::Error::new(e).context("the key does not open it")
            }
            _ => e.into(),
        })
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;
    use rusqlite::limits::Limit;

    use super::{KEY_BYTES, unlock};
    use crate::db::open_memory;

    /// What `unlock` says on a connection that refuses any statement longer than `bytes`.
    fn refused_past(bytes: i32) -> String {
        let conn: Connection = open_memory().unwrap();
        conn.set_limit(Limit::SQLITE_LIMIT_SQL_LENGTH, bytes)
            .unwrap();
        format!("{:#}", unlock(&conn, &[0x5a; KEY_BYTES]).unwrap_err())
    }

    #[test]
    fn a_refused_key_statement_passes_no_sqlite_error_on() {
        // Long enough for the cipher check, too short for the key.
        assert_eq!(refused_past(40), "SQLite refused the key");
    }

    #[test]
    fn no_key_is_given_before_the_cipher_is_seen() {
        let said = refused_past(10);
        assert!(said.starts_with("this build has no SQLCipher"), "{said}");
    }
}
