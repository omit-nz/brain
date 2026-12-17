//! The floors of folders outside the vault that brain shows a model the text of: a memory index
//! the person named. A floor file there is only a request, as in the vault: the person accepts it
//! at a terminal, the record keeps what they accepted, and a file that is deleted, changed since,
//! or that nobody accepted never opens the folder.

use std::path::Path;

use anyhow::Context;
use brain_note::floor::{self, Floor};
use brain_note::norm::{normalise, spelled};
use rusqlite::{OptionalExtension, params};

use crate::floors::{File, floor_of, floor_records, held_elsewhere, list, read_file, refuse_held};
use crate::store::Store;

/// The vault column of a record about a folder outside every vault.
const OUTSIDE: &str = "";

fn key(folder: &Path) -> anyhow::Result<String> {
    normalise(folder)
        .with_context(|| format!("{}: brain cannot compare that path", folder.display()))
}

impl Store {
    /// The floor accepted for `folder`, outside the vault, if any, whatever its file says now.
    pub fn outside_record(&self, folder: &Path) -> anyhow::Result<Option<Floor>> {
        let records = floor_records(&self.conn, OUTSIDE, &key(folder)?)?;
        Ok(records.into_iter().reduce(|a, b| floor::strictest(&a, &b)))
    }

    /// The folders other than `folder`, outside the vault, that hold `floor`'s id at another floor.
    pub fn outside_held_elsewhere(
        &self,
        folder: &Path,
        floor: &Floor,
    ) -> anyhow::Result<Vec<String>> {
        held_elsewhere(&self.conn, OUTSIDE, &key(folder)?, floor)
    }

    /// Refuses a floor for `folder`, outside the vault, with no id or with another folder's.
    pub fn refuse_outside_shared_id(&self, folder: &Path, floor: &Floor) -> anyhow::Result<()> {
        refuse_held(floor, || self.outside_held_elsewhere(folder, floor))
    }

    /// The person accepts `shown`, the floor they were shown for `folder`, outside the vault: its
    /// id names the record, which holds this floor from now on whatever becomes of the file, and
    /// takes the place of what was accepted for `folder` before. The file counts as seen only if
    /// it still asks for what was shown; otherwise the folder reads as owner only.
    pub fn accept_outside_floor(&self, folder: &Path, shown: &Floor) -> anyhow::Result<()> {
        let key = key(folder)?;
        self.refuse_outside_shared_id(folder, shown)?;
        let id = shown.id.as_deref().context("the floor holds no id")?;
        let tier = shown.tier.context("the floor holds no tier")?;
        let seen = read_file(folder).filter(|file| file.floor.as_ref() == Some(shown));
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO floors_accepted(id, tier, providers, people) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET tier = excluded.tier, providers = excluded.providers,
                                           people = excluded.people",
            params![
                id,
                tier.as_str(),
                list(&shown.providers),
                list(&shown.people)
            ],
        )?;
        tx.execute(
            "DELETE FROM floor_paths WHERE vault = ?1 AND folder = ?2 AND id != ?3",
            params![OUTSIDE, key, id],
        )?;
        tx.execute(
            "INSERT OR IGNORE INTO floor_paths(vault, id, folder) VALUES (?1, ?2, ?3)",
            params![OUTSIDE, id, key],
        )?;
        tx.execute(
            "DELETE FROM floor_seen WHERE vault = ?1 AND folder = ?2",
            params![OUTSIDE, key],
        )?;
        if let Some(File { hash, .. }) = seen {
            tx.execute(
                "INSERT INTO floor_seen(vault, folder, hash, id, tier, providers, people)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    OUTSIDE,
                    key,
                    hash,
                    id,
                    tier.as_str(),
                    list(&shown.providers),
                    list(&shown.people)
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The person sets the floor of `folder`, outside the vault, which holds no floor file: a code
    /// folder is somebody's repository, and sessions are kept from a caller by the record alone.
    /// The record keeps its id when the folder has one, so setting it again changes it.
    pub fn set_outside_floor(&self, folder: &Path, floor: &Floor) -> anyhow::Result<()> {
        let key = key(folder)?;
        let tier = floor.tier.context("a floor to set has a tier")?;
        let id = self
            .conn
            .query_row(
                "SELECT id FROM floor_paths WHERE vault = ?1 AND folder = ?2",
                params![OUTSIDE, key],
                |r| r.get::<_, String>(0),
            )
            .optional()?
            .unwrap_or_else(|| uuid::Uuid::now_v7().to_string());
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO floors_accepted(id, tier, providers, people) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET tier = excluded.tier, providers = excluded.providers,
                                           people = excluded.people",
            params![
                id,
                tier.as_str(),
                list(&floor.providers),
                list(&floor.people)
            ],
        )?;
        // A project's name is made from the folder as the tool saw it, which may be a link's own
        // spelling, so both the resolved folder and the one typed are the record's.
        let typed = spelled(folder).unwrap_or_else(|| key.clone());
        for folder in [&key, &typed] {
            tx.execute(
                "INSERT OR IGNORE INTO floor_paths(vault, id, folder) VALUES (?1, ?2, ?3)",
                params![OUTSIDE, id, folder],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Every folder outside the vault the person accepted a floor for, as the one path normaliser
    /// names it, with that floor. A floor file in such a folder changes nothing here: the record
    /// is the floor.
    pub fn outside_accepted(&self) -> anyhow::Result<Vec<(String, Floor)>> {
        let mut st = self.conn.prepare(
            "SELECT p.folder, a.tier, a.providers, a.people, a.id FROM floor_paths p
             JOIN floors_accepted a ON a.id = p.id WHERE p.vault = ?1",
        )?;
        let rows = st.query_map([OUTSIDE], |r| {
            Ok((
                r.get(0)?,
                floor_of(r.get(1)?, r.get(2)?, r.get(3)?, Some(r.get(4)?)),
            ))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The floor in force for `folder`, outside the vault: what the person accepted for it, held
    /// whether or not its file is still there; a file that changed since, or that was never
    /// accepted, is owner only. A folder with neither is open.
    pub fn outside_floor(&self, folder: &Path) -> anyhow::Result<Floor> {
        let key = key(folder)?;
        let accepted = self
            .conn
            .query_row(
                "SELECT a.tier, a.providers, a.people, a.id FROM floor_paths p
                 JOIN floors_accepted a ON a.id = p.id
                 WHERE p.vault = ?1 AND p.folder = ?2",
                params![OUTSIDE, key],
                |r| Ok(floor_of(r.get(0)?, r.get(1)?, r.get(2)?, Some(r.get(3)?))),
            )
            .optional()?;
        let mut floor = accepted.unwrap_or_else(Floor::open);
        let seen: Option<Vec<u8>> = self
            .conn
            .query_row(
                "SELECT hash FROM floor_seen WHERE vault = ?1 AND folder = ?2",
                params![OUTSIDE, key],
                |r| r.get(0),
            )
            .optional()?;
        match (read_file(folder), seen) {
            (None, _) => {}
            (Some(File { hash, .. }), Some(seen)) if hash == seen => {}
            (Some(_), _) => {
                floor = floor::strictest(&floor, &Floor::owner_only());
            }
        }
        Ok(floor)
    }
}
