//! The tools a person connected, as the store keeps them: one row each, minted at a terminal.
//! The id is a bearer handle the tool's registration carries; it is kept whole because the hooks
//! staged for a tool are re-emitted from it. A revoked row stays, so its id is never minted again.

use std::path::Path;

use brain_note::floor::Tier;
use brain_note::norm::normalise;
use rusqlite::{OptionalExtension, params};

use crate::store::Store;

/// What connecting a tool declares of it.
pub struct NewCaller<'a> {
    pub provider: &'a str,
    /// Which tool it is, which says where its config folder is while it runs.
    pub tool: &'a str,
    pub tier: Tier,
    pub person: Option<&'a str>,
    /// The folder the tool keeps its own config in, as the person wrote it; an id presented from
    /// another is refused.
    pub config_dir: Option<&'a str>,
    /// Where the tool's sessions are kept when it was given a root of its own; `none` for none.
    pub sessions_root: Option<&'a str>,
}

/// `config` as seats are compared: one form for every way of writing the folder. It is not a
/// path to show anyone.
pub fn seat_key(config: &Path) -> String {
    normalise(config).unwrap_or_else(|| config.display().to_string())
}

/// A caller row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallerRow {
    pub id: String,
    pub provider: String,
    pub tool: String,
    pub tier: Tier,
    pub person: Option<String>,
    pub config_dir: Option<String>,
    pub sessions_root: Option<String>,
    pub created: String,
    pub revoked: bool,
}

impl CallerRow {
    /// Whether this seat was connected on the config folder `config`, however it is spelled.
    pub fn sits_on(&self, config: &Path) -> bool {
        let held = self.config_dir.as_deref();
        held.is_some_and(|held| seat_key(Path::new(held)) == seat_key(config))
    }
}

const COLUMNS: &str =
    "id, provider, tier, person, config_dir, sessions_root, created, revoked, tool";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<CallerRow> {
    let tier: String = r.get(2)?;
    Ok(CallerRow {
        id: r.get(0)?,
        provider: r.get(1)?,
        // The table's check lets only the three through; a word brain cannot read is the least
        // trust, so it never raises any.
        tier: Tier::parse(&tier).unwrap_or(Tier::Consumer),
        person: r.get(3)?,
        config_dir: r.get(4)?,
        sessions_root: r.get(5)?,
        created: r.get(6)?,
        revoked: r.get(7)?,
        tool: r.get(8)?,
    })
}

impl Store {
    /// Records a caller under `id`. Returns the live callers before it on the same config folder:
    /// a connect again replaces the seat, but only once the tool carries the new id, so these are
    /// revoked by the caller of this, not here.
    pub fn mint_caller(
        &self,
        id: &str,
        new: &NewCaller<'_>,
        created: &str,
    ) -> anyhow::Result<Vec<String>> {
        let tx = self.conn.unchecked_transaction()?;
        let replaced: Vec<String> = match new.config_dir {
            Some(dir) => {
                let key = seat_key(Path::new(dir));
                let mut st = tx.prepare(
                    "SELECT id, config_dir FROM callers
                     WHERE config_dir IS NOT NULL AND revoked = 0",
                )?;
                let live = st
                    .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                    .collect::<Result<Vec<_>, _>>()?;
                live.into_iter()
                    .filter(|(_, held)| seat_key(Path::new(held)) == key)
                    .map(|(id, _)| id)
                    .collect()
            }
            None => Vec::new(),
        };
        tx.execute(
            "INSERT INTO callers(id, provider, tier, person, config_dir, sessions_root, created, tool)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                id,
                new.provider,
                new.tier.as_str(),
                new.person,
                new.config_dir,
                new.sessions_root,
                created,
                new.tool
            ],
        )?;
        tx.commit()?;
        Ok(replaced)
    }

    /// The caller `id` names, revoked or not; none for an id never minted.
    pub fn caller(&self, id: &str) -> anyhow::Result<Option<CallerRow>> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {COLUMNS} FROM callers WHERE id = ?1"),
                [id],
                row,
            )
            .optional()?)
    }

    /// Every caller, oldest first.
    pub fn callers(&self) -> anyhow::Result<Vec<CallerRow>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {COLUMNS} FROM callers ORDER BY created, id"
        ))?;
        Ok(st.query_map([], row)?.collect::<Result<_, _>>()?)
    }

    /// Revokes the caller `id` names. Whether it was live.
    pub fn revoke_caller(&self, id: &str) -> anyhow::Result<bool> {
        Ok(self.conn.execute(
            "UPDATE callers SET revoked = 1 WHERE id = ?1 AND revoked = 0",
            [id],
        )? > 0)
    }
}
