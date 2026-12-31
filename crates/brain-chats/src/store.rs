//! `messages.db`: what a caller reads of it, and the person's pick.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use brain_index::db::{self, Durability, Migrations};
use brain_platform::clock::{Clock, SystemClock};
use brain_whatsapp_wire::proto::Envelope;
use rusqlite::{Connection, params};

/// Nothing here can be read again from anywhere else, so it is kept as `Full`.
pub(crate) const MIGRATIONS: &Migrations = &Migrations {
    namespace: "chats",
    steps: &[("0001_chats", include_str!("../migrations/0001_chats.sql"))],
};

/// How long a search waits for a write to end.
const BUSY: Duration = Duration::from_secs(5);

pub struct Store {
    pub(crate) conn: Connection,
    clock: Arc<dyn Clock>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chat {
    pub id: String,
    pub name: Option<String>,
    pub is_group: bool,
    pub picked: bool,
}

/// A message that arrived and was not deleted. `text` is `None` for media with no caption.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub at_ms: i64,
    pub from_me: bool,
    pub kind: String,
    pub text: Option<String>,
    /// A document's name.
    pub file_name: Option<String>,
    /// A voice message's length.
    pub seconds: Option<u32>,
}

/// What the person asked of the reader's account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    Pair,
    Unlink,
}

/// The connection as the reader last said it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub cursor: u64,
    pub state: String,
    pub self_jid: Option<String>,
    pub banned_until: Option<i64>,
    /// The link code to draw, while the state is `qr`.
    pub qr: Option<String>,
    pub progress: Option<u32>,
    pub request: Option<Request>,
}

impl Link {
    pub fn paired(&self) -> bool {
        // A link code means the reader has no session, whatever account is still recorded.
        self.self_jid.is_some() && !matches!(self.state.as_str(), "logged-out" | "qr")
    }
}

impl Store {
    /// The store in the data folder `data`, made if it is not there.
    pub fn open(data: &Path) -> anyhow::Result<Store> {
        let conn = db::open(&data.join(crate::FILE), MIGRATIONS, Durability::Full)?;
        // A run that ended with a reader in the way left removed words in the log.
        crate::ingest::scrub(&conn, crate::ingest::vacuum);
        Ok(Store {
            conn,
            clock: Arc::new(SystemClock),
        })
    }

    /// The store as a search reads it: never made, migrated, scrubbed or vacuumed. `None` when
    /// no chat was ever stored; an error when it is behind this brain, ahead of it, or cannot be
    /// opened.
    pub fn open_to_read(data: &Path) -> anyhow::Result<Option<Store>> {
        let file = data.join(crate::FILE);
        if !file.try_exists()? {
            return Ok(None);
        }
        let conn = db::open_current(&file, MIGRATIONS, Durability::Full, BUSY)?;
        Ok(Some(Store {
            conn,
            clock: Arc::new(SystemClock),
        }))
    }

    /// Whether the person picked any chat.
    pub fn any_picked(&self) -> anyhow::Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM chats WHERE picked_at IS NOT NULL)",
            [],
            |r| r.get(0),
        )?)
    }

    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Store {
        self.clock = clock;
        self
    }

    fn now_ms(&self) -> i64 {
        self.clock.now().as_millisecond()
    }

    /// Stores what the reader sent and returns the sequence number to ack.
    pub fn apply(&mut self, batch: &[Envelope]) -> anyhow::Result<u64> {
        Ok(crate::ingest::apply(&self.conn, batch, self.now_ms())?)
    }

    /// Tries again to empty a log that still holds removed words. False while it still does.
    pub(crate) fn scrub(&self) -> bool {
        crate::ingest::scrub(&self.conn, crate::ingest::vacuum);
        let due = self
            .conn
            .query_row("SELECT scrub FROM link", [], |r| r.get::<_, bool>(0));
        matches!(due, Ok(false))
    }

    /// Whether WhatsApp's ban of the account still runs.
    pub(crate) fn banned(&self, link: &Link) -> bool {
        link.banned_until.is_some_and(|until| until > self.now_ms())
    }

    pub fn link(&self) -> anyhow::Result<Link> {
        Ok(self.conn.query_row(
            "SELECT cursor, state, self_jid, banned_until, qr, progress, request FROM link",
            [],
            |r| {
                Ok(Link {
                    cursor: r.get::<_, i64>(0)? as u64,
                    state: r.get(1)?,
                    self_jid: r.get(2)?,
                    banned_until: r.get(3)?,
                    qr: r.get(4)?,
                    progress: r.get(5)?,
                    request: match r.get::<_, Option<String>>(6)?.as_deref() {
                        Some("pair") => Some(Request::Pair),
                        Some("unlink") => Some(Request::Unlink),
                        _ => None,
                    },
                })
            },
        )?)
    }

    pub fn ask(&mut self, request: Option<Request>) -> anyhow::Result<()> {
        let request = request.map(|r| match r {
            Request::Pair => "pair",
            Request::Unlink => "unlink",
        });
        self.conn
            .execute("UPDATE link SET request = ?1", [request])?;
        Ok(())
    }

    /// The reader's spool is gone, and its count with it.
    pub(crate) fn rewind(&mut self) -> anyhow::Result<()> {
        self.conn
            .execute("UPDATE link SET cursor = 0 WHERE cursor != 0", [])?;
        Ok(())
    }

    /// The account is connected, so a pair ask is done. An unlink asked meanwhile stands.
    pub(crate) fn paired_as_asked(&mut self) -> anyhow::Result<()> {
        self.conn
            .execute("UPDATE link SET request = NULL WHERE request = 'pair'", [])?;
        Ok(())
    }

    /// There is no reader to run. What the person asked stands, and waits for one.
    pub(crate) fn no_reader(&mut self) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE link SET state = 'no-reader', qr = NULL, progress = NULL",
            [],
        )?;
        Ok(())
    }

    /// The account is no longer linked. What was said stays, and so does a new pair request.
    pub fn forget_account(&mut self) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE link SET self_jid = NULL, state = 'unpaired', qr = NULL, progress = NULL,
               banned_until = NULL, request = nullif(request, 'unlink')",
            [],
        )?;
        Ok(())
    }

    /// Every chat, in the order first seen.
    pub fn chats(&self) -> anyhow::Result<Vec<Chat>> {
        let mut st = self.conn.prepare(
            "SELECT id, name, is_group, picked_at IS NOT NULL FROM chats ORDER BY created_at, rowid",
        )?;
        let chats = st.query_map([], |r| {
            Ok(Chat {
                id: r.get(0)?,
                name: r.get(1)?,
                is_group: r.get(2)?,
                picked: r.get(3)?,
            })
        })?;
        Ok(chats.collect::<Result<_, _>>()?)
    }

    /// Picks a chat, or takes the pick back. False when there is no such chat.
    pub fn pick(&mut self, chat: &str, picked: bool) -> anyhow::Result<bool> {
        let at = picked.then(|| self.now_ms());
        let changed = self.conn.execute(
            "UPDATE chats SET picked_at = ?2 WHERE id = ?1",
            params![chat, at],
        )?;
        Ok(changed > 0)
    }

    /// A chat's messages, in the order they were said.
    pub fn messages(&self, chat: &str) -> anyhow::Result<Vec<Message>> {
        let mut st = self.conn.prepare(
            "SELECT at, from_me, kind, text, file_name, seconds FROM messages
             WHERE chat_id = ?1 AND NOT deleted ORDER BY at, seq",
        )?;
        let messages = st.query_map([chat], |r| {
            Ok(Message {
                at_ms: r.get(0)?,
                from_me: r.get(1)?,
                kind: r.get(2)?,
                text: r.get(3)?,
                file_name: r.get(4)?,
                seconds: r.get(5)?,
            })
        })?;
        Ok(messages.collect::<Result<_, _>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ending_a_pair_ask_leaves_an_unlink_asked_meanwhile() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path()).unwrap();
        for (asked, left) in [
            (Request::Unlink, Some(Request::Unlink)),
            (Request::Pair, None),
        ] {
            store.ask(Some(asked)).unwrap();
            store.paired_as_asked().unwrap();
            assert_eq!(store.link().unwrap().request, left);
        }
    }
}
