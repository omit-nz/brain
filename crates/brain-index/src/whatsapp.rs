//! The store's WhatsApp tables. `wa_session` is the port's storage and only bytes here: its caller
//! hashes the keys and seals the values.

use std::time::Duration;

use anyhow::Context;
use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use crate::store::Store;

/// How long a write waits for other writers, retrying, before it fails: a message not stored is
/// not acknowledged, so waiting beats failing.
pub const WAIT: Duration = Duration::from_secs(30);

/// The linked account's row.
#[derive(Debug, PartialEq, Eq)]
pub struct WaAccount {
    /// The vault its chats belong to.
    pub vault: String,
    pub state: WaState,
    /// When WhatsApp's temporary ban of it ends.
    pub ban_until: Option<Timestamp>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaState {
    Linking,
    Linked,
    Unlinked,
    /// Stopped until the person links again, with the session kept.
    Attention,
}

impl WaState {
    const ALL: [WaState; 4] = [
        WaState::Linking,
        WaState::Linked,
        WaState::Unlinked,
        WaState::Attention,
    ];

    fn name(self) -> &'static str {
        match self {
            WaState::Linking => "linking",
            WaState::Linked => "linked",
            WaState::Unlinked => "unlinked",
            WaState::Attention => "attention",
        }
    }
}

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
    pub fn wa_account(&self) -> anyhow::Result<Option<WaAccount>> {
        let row: Option<(String, String, Option<String>)> = self
            .conn
            .query_row("SELECT vault, state, ban_until FROM wa_account", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .optional()?;
        row.map(|(vault, state, ban_until)| {
            let state = WaState::ALL
                .into_iter()
                .find(|s| s.name() == state)
                .with_context(|| {
                    format!("the WhatsApp account is in no state brain has: {state}")
                })?;
            Ok(WaAccount {
                vault,
                state,
                ban_until: ban_until.map(|at| at.parse()).transpose()?,
            })
        })
        .transpose()
    }

    pub fn wa_set_state(&self, state: WaState) -> anyhow::Result<()> {
        self.wa_write(|tx| {
            tx.0.execute("UPDATE wa_account SET state = ?1", [state.name()])?;
            Ok(())
        })
    }

    /// Records a temporary ban's code and end, or that there is none.
    pub fn wa_set_ban(&self, ban: Option<(i32, Timestamp)>) -> anyhow::Result<()> {
        self.wa_write(|tx| {
            tx.0.execute(
                "UPDATE wa_account SET ban_code = ?1, ban_until = ?2",
                params![ban.map(|b| b.0), ban.map(|b| b.1.to_string())],
            )?;
            Ok(())
        })
    }

    /// How many connections were tried since one last stayed up.
    pub fn wa_backoff(&self) -> anyhow::Result<u32> {
        let attempt = self
            .conn
            .query_row("SELECT attempt FROM wa_backoff", [], |r| r.get(0))
            .optional()?;
        Ok(attempt.unwrap_or(0))
    }

    pub fn wa_set_backoff(&self, attempt: u32) -> anyhow::Result<()> {
        self.wa_write(|tx| {
            tx.0.execute(
                "INSERT INTO wa_backoff(id, attempt) VALUES (1, ?1)
                 ON CONFLICT(id) DO UPDATE SET attempt = excluded.attempt",
                [attempt],
            )?;
            Ok(())
        })
    }

    /// Whether no session is stored, so there is nothing to connect with.
    pub fn wa_session_empty(&self) -> anyhow::Result<bool> {
        Ok(self
            .conn
            .query_row("SELECT NOT EXISTS(SELECT 1 FROM wa_session)", [], |r| {
                r.get(0)
            })?)
    }

    /// Keeps `lid` to be resolved to its number later, unless any of `hashes`, its chat's and
    /// its own, is held.
    pub fn wa_pend_lid(&self, lid: &str, hashes: &[&[u8]], now: Timestamp) -> anyhow::Result<()> {
        self.wa_write(|tx| {
            for hash in hashes {
                if tx.held(hash)? {
                    return Ok(());
                }
            }
            tx.0.execute(
                "INSERT INTO wa_pending_lids(lid, first_seen, tries) VALUES (?1, ?2, 0)
                 ON CONFLICT(lid) DO NOTHING",
                params![lid, now.to_string()],
            )?;
            Ok(())
        })
    }

    /// The linked ids still without a number, each with how often it was looked up.
    pub fn wa_pending_lids(&self) -> anyhow::Result<Vec<(String, u32)>> {
        let mut st = self
            .conn
            .prepare("SELECT lid, tries FROM wa_pending_lids ORDER BY lid")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn wa_lids_tried(&self, lids: &[String]) -> anyhow::Result<()> {
        self.wa_write(|tx| {
            for lid in lids {
                tx.0.execute(
                    "UPDATE wa_pending_lids SET tries = tries + 1 WHERE lid = ?1",
                    [lid],
                )?;
            }
            Ok(())
        })
    }

    pub fn wa_lid_resolved(&self, lid: &str) -> anyhow::Result<()> {
        self.wa_write(|tx| {
            tx.0.execute("DELETE FROM wa_pending_lids WHERE lid = ?1", [lid])?;
            Ok(())
        })
    }
}
