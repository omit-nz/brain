//! The store's WhatsApp tables. `wa_session` is the port's storage and only bytes here: its caller
//! hashes the keys and seals the values.

use std::time::Duration;

use anyhow::Context;
use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use crate::db;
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
    /// What was asked of the daemon and not yet done, and when.
    pub request: Option<(WaRequest, Timestamp)>,
    /// The last digits of the linked number.
    pub number_tail: Option<String>,
    /// Whether the person has said which chats to keep out, since this link was made.
    pub reviewed: bool,
}

/// What a door asks the daemon to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaRequest {
    Link,
    Unlink,
}

impl WaRequest {
    const ALL: [WaRequest; 2] = [WaRequest::Link, WaRequest::Unlink];

    fn name(self) -> &'static str {
        match self {
            WaRequest::Link => "linking",
            WaRequest::Unlink => "unlink",
        }
    }
}

/// The `meta` key of what last went wrong with the link, as a person is told it.
const SAID: &str = "whatsapp.said";

/// A chat brain has lines of.
#[derive(Debug, PartialEq, Eq)]
pub struct WaChat {
    pub id: i64,
    pub name: String,
    pub group: bool,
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

    /// Records that the person holds the chat whose address hashes to `jid_hash`, and deletes
    /// what the store has of it, its name included.
    fn hold(&self, jid_hash: &[u8]) -> anyhow::Result<()> {
        self.0.execute(
            "INSERT INTO wa_holds(jid_hash, held_by) VALUES (?1, 'person')
             ON CONFLICT DO NOTHING",
            [jid_hash],
        )?;
        for table in ["wa_lines", "wa_pending", "wa_days"] {
            self.0.execute(
                &format!(
                    "DELETE FROM {table}
                     WHERE chat IN (SELECT id FROM wa_chats WHERE jid_hash = ?1)"
                ),
                [jid_hash],
            )?;
        }
        self.0
            .execute("DELETE FROM wa_chats WHERE jid_hash = ?1", [jid_hash])?;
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
        type Row = (
            String,
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            bool,
        );
        let row: Option<Row> = self
            .conn
            .query_row(
                "SELECT vault, state, ban_until, request, asked_at, number_tail, reviewed
                 FROM wa_account",
                [],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                    ))
                },
            )
            .optional()?;
        row.map(
            |(vault, state, ban_until, request, asked_at, number_tail, reviewed)| {
                let state = WaState::ALL
                    .into_iter()
                    .find(|s| s.name() == state)
                    .with_context(|| {
                        format!("the WhatsApp account is in no state brain has: {state}")
                    })?;
                let request = request
                    .map(|asked| {
                        let what = WaRequest::ALL
                            .into_iter()
                            .find(|r| r.name() == asked)
                            .with_context(|| format!("brain has no WhatsApp request {asked}"))?;
                        let at = asked_at.context("a WhatsApp request says no time")?;
                        anyhow::Ok((what, at.parse()?))
                    })
                    .transpose()?;
                Ok(WaAccount {
                    vault,
                    state,
                    ban_until: ban_until.map(|at| at.parse()).transpose()?,
                    request,
                    number_tail,
                    reviewed,
                })
            },
        )
        .transpose()
    }

    /// Asks the daemon for `what`, replacing an older request. It links nothing: the account's
    /// row, made when there is none, is `unlinked` until the daemon says otherwise, and an
    /// account that is not keeps its vault.
    pub fn wa_request(&self, vault: &str, what: WaRequest, now: Timestamp) -> anyhow::Result<()> {
        self.wa_write(|tx| {
            tx.0.execute(
                "INSERT INTO wa_account(id, vault, state, request, asked_at)
                 VALUES (1, ?1, 'unlinked', ?2, ?3)
                 ON CONFLICT(id) DO UPDATE SET request = ?2, asked_at = ?3,
                     vault = CASE WHEN state = 'unlinked' THEN ?1 ELSE vault END",
                params![vault, what.name(), now.to_string()],
            )?;
            Ok(())
        })
    }

    /// Drops the request, if it is still for `what`.
    pub fn wa_drop_request(&self, what: WaRequest) -> anyhow::Result<()> {
        self.wa_write(|tx| {
            tx.0.execute(
                "UPDATE wa_account SET request = NULL WHERE request = ?1",
                [what.name()],
            )?;
            Ok(())
        })
    }

    /// Starts linking, for a yes in a window: nothing, and `false`, unless a link is still asked
    /// for. With no session kept the link is a new one, which nobody has reviewed.
    pub fn wa_start_linking(&self, now: Timestamp) -> anyhow::Result<bool> {
        self.wa_write(|tx| {
            let rows = tx.0.execute(
                "UPDATE wa_account SET state = 'linking', request = NULL, asked_at = ?1,
                     reviewed = reviewed AND EXISTS(SELECT 1 FROM wa_session)
                 WHERE request = ?2",
                params![now.to_string(), WaRequest::Link.name()],
            )?;
            Ok(rows == 1)
        })
    }

    /// Records a login of the number ending `tail`, for an account being linked or linked.
    pub fn wa_linked(&self, tail: &str) -> anyhow::Result<()> {
        self.wa_write(|tx| {
            tx.0.execute(
                "UPDATE wa_account SET state = 'linked', number_tail = ?1
                 WHERE state IN ('linking', 'linked')",
                [tail],
            )?;
            Ok(())
        })
    }

    /// The chats brain has anything of, by name. A held chat is none of them.
    pub fn wa_chats(&self) -> anyhow::Result<Vec<WaChat>> {
        let mut st = self
            .conn
            .prepare("SELECT id, name, is_group FROM wa_chats ORDER BY name, id")?;
        let rows = st.query_map([], |r| {
            Ok(WaChat {
                id: r.get(0)?,
                name: r.get(1)?,
                group: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// What the person said of the chats they were shown: each of `chats` is held and its words
    /// deleted, and the account is reviewed, all at once, so nothing is rendered in between.
    pub fn wa_review(&self, chats: &[i64]) -> anyhow::Result<()> {
        self.wa_write(|tx| {
            for id in chats {
                let hash: Option<Vec<u8>> =
                    tx.0.query_row("SELECT jid_hash FROM wa_chats WHERE id = ?1", [id], |r| {
                        r.get(0)
                    })
                    .optional()?;
                if let Some(hash) = hash {
                    tx.hold(&hash)?;
                }
            }
            tx.0.execute("UPDATE wa_account SET reviewed = 1", [])?;
            Ok(())
        })?;
        db::forget_wal(&self.conn, "main")
    }

    /// Deletes the session and what belongs to one connection of it, and marks the account
    /// unlinked. Chats, lines and holds stay.
    pub fn wa_forget(&self) -> anyhow::Result<()> {
        self.wa_write(|tx| {
            tx.0.execute_batch(
                "DELETE FROM wa_session;
                 DELETE FROM wa_pending_lids;
                 DELETE FROM wa_backoff;
                 UPDATE wa_account SET state = 'unlinked', number_tail = NULL,
                     ban_code = NULL, ban_until = NULL;",
            )?;
            Ok(())
        })?;
        db::forget_wal(&self.conn, "main")
    }

    /// Keeps what a person is to be told of the link, or that there is nothing. What is already
    /// kept is not told again.
    pub fn wa_say(&self, what: &str) -> anyhow::Result<()> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        if self.wa_said()?.unwrap_or_default() != what {
            self.set_meta(SAID, what)?;
            tx.execute("UPDATE wa_account SET told = 0", [])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// What there is to say of the link.
    pub fn wa_said(&self) -> anyhow::Result<Option<String>> {
        Ok(self.meta(SAID)?.filter(|said| !said.is_empty()))
    }

    /// `wa_said`, the first time it is asked for only.
    pub fn wa_tell(&self) -> anyhow::Result<Option<String>> {
        let Some(said) = self.wa_said()? else {
            return Ok(None);
        };
        let untold = self
            .conn
            .execute("UPDATE wa_account SET told = 1 WHERE told = 0", [])?;
        Ok((untold == 1).then_some(said))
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
