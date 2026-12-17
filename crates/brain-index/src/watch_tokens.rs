//! The tokens a room watch carries in place of a caller id: one row a printed command, kept by the
//! hash of the token, so the store holds nothing a watch can be started with.

use rusqlite::{OptionalExtension, params};

use crate::store::Store;

/// What a token stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatchToken {
    /// The caller that joined, none for one brain could not place.
    pub caller: Option<String>,
    pub room: String,
    pub reader: String,
}

impl Store {
    /// Records the token `hash` for `caller` in `room` as `reader`, good for `idle` seconds from
    /// `now`, and drops the tokens that have lapsed.
    pub fn add_watch_token(
        &self,
        hash: &str,
        caller: Option<&str>,
        room: &str,
        reader: &str,
        now: i64,
        idle: i64,
    ) -> anyhow::Result<()> {
        self.conn
            .execute("DELETE FROM watch_tokens WHERE expires <= ?1", [now])?;
        self.conn.execute(
            "INSERT INTO watch_tokens(hash, caller, room, reader, expires)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![hash, caller, room, reader, now + idle],
        )?;
        Ok(())
    }

    /// What the token `hash` stands for; none for one that is unknown or has lapsed, which is
    /// dropped. A look slides nothing: a token tried for the wrong room is no use of it.
    pub fn watch_token(&self, hash: &str, now: i64) -> anyhow::Result<Option<WatchToken>> {
        let row = self
            .conn
            .query_row(
                "SELECT caller, room, reader, expires FROM watch_tokens WHERE hash = ?1",
                [hash],
                |r| {
                    Ok((
                        WatchToken {
                            caller: r.get(0)?,
                            room: r.get(1)?,
                            reader: r.get(2)?,
                        },
                        r.get::<_, i64>(3)?,
                    ))
                },
            )
            .optional()?;
        let Some((token, expires)) = row else {
            return Ok(None);
        };
        if expires <= now {
            self.conn
                .execute("DELETE FROM watch_tokens WHERE hash = ?1", [hash])?;
            return Ok(None);
        }
        Ok(Some(token))
    }

    /// Makes the token `hash` good for `idle` more seconds from `now`: a read pass was made with it.
    pub fn slide_watch_token(&self, hash: &str, now: i64, idle: i64) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE watch_tokens SET expires = ?2 WHERE hash = ?1",
            params![hash, now + idle],
        )?;
        Ok(())
    }

    /// Deletes the tokens `caller` holds for `reader` in `room`, and says how many. The match on
    /// the caller is null safe, so a caller brain could not place deletes only the tokens of its
    /// own kind and never another's.
    pub fn delete_watch_tokens(
        &self,
        caller: Option<&str>,
        room: &str,
        reader: &str,
    ) -> anyhow::Result<usize> {
        Ok(self.conn.execute(
            "DELETE FROM watch_tokens WHERE caller IS ?1 AND room = ?2 AND reader = ?3",
            params![caller, room, reader],
        )?)
    }
}
