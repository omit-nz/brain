//! The store's WhatsApp tables. `wa_session` is the port's storage and only bytes here: its caller
//! hashes the keys and seals the values.

use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use crate::store::Store;

/// How long a write waits for other writers, retrying, before it fails: a message not stored is
/// not acknowledged, so waiting beats failing.
const WAIT: Duration = Duration::from_secs(30);

/// One transaction over the WhatsApp tables.
pub struct WaTx<'a>(&'a Connection);

impl WaTx<'_> {
    pub fn get(&self, key: &[u8]) -> anyhow::Result<Option<Vec<u8>>> {
        Ok(self
            .0
            .prepare_cached("SELECT value FROM wa_session WHERE key = ?1")?
            .query_row([key], |r| r.get(0))
            .optional()?)
    }

    /// Every row whose key starts with `prefix`, in key order.
    pub fn scan(&self, prefix: &[u8]) -> anyhow::Result<Vec<(Vec<u8>, Vec<u8>)>> {
        let mut st = self.0.prepare_cached(
            "SELECT key, value FROM wa_session
             WHERE key >= ?1 AND (?2 IS NULL OR key < ?2) ORDER BY key",
        )?;
        let rows = st.query_map(params![prefix, past(prefix)], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn put(&self, key: &[u8], value: &[u8]) -> anyhow::Result<()> {
        self.0
            .prepare_cached(
                "INSERT INTO wa_session(key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            )?
            .execute(params![key, value])?;
        Ok(())
    }

    pub fn delete(&self, key: &[u8]) -> anyhow::Result<()> {
        self.0
            .prepare_cached("DELETE FROM wa_session WHERE key = ?1")?
            .execute([key])?;
        Ok(())
    }

    /// Whether anyone holds the chat whose address hashes to `jid_hash`.
    pub fn held(&self, jid_hash: &[u8]) -> anyhow::Result<bool> {
        Ok(self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM wa_holds WHERE jid_hash = ?1)",
            [jid_hash],
            |r| r.get(0),
        )?)
    }
}

/// The first key after every key that starts with `prefix`; `None` when there is none.
fn past(prefix: &[u8]) -> Option<Vec<u8>> {
    let last = prefix.iter().rposition(|&b| b < 0xff)?;
    let mut end = prefix[..=last].to_vec();
    end[last] += 1;
    Some(end)
}

impl Store {
    /// Reads one snapshot of the WhatsApp tables.
    pub fn wa_read<T>(&self, f: impl FnOnce(&WaTx) -> anyhow::Result<T>) -> anyhow::Result<T> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Deferred)?;
        f(&WaTx(&tx))
    }

    /// Runs `f` in one transaction that holds the write lock from its first read, so nothing it
    /// read changes before it commits. An error leaves nothing written.
    pub fn wa_write<T>(&self, f: impl FnOnce(&WaTx) -> anyhow::Result<T>) -> anyhow::Result<T> {
        self.conn.busy_timeout(WAIT)?;
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let done = f(&WaTx(&tx))?;
        tx.commit()?;
        Ok(done)
    }
}
