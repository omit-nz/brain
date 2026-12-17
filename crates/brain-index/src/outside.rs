//! The floors of folders outside the vault that brain shows a model the text of: a memory index
//! the person named. A floor file there is only a request, as in the vault: the person accepts it
//! at a terminal and the record holds. A file deleted since leaves the record in force, and one
//! that asks for anything but the record reads as owner only.

use std::path::Path;

use anyhow::Context;
use brain_note::floor::Floor;
use brain_note::norm::normalise;
use rusqlite::{OptionalExtension, params};

use crate::Index;
use crate::floors::{floor_of, read_file, record};
use crate::store::Store;

/// The vault column of a record about a folder outside every vault.
const OUTSIDE: &str = "";

fn key(folder: &Path) -> anyhow::Result<String> {
    normalise(folder)
        .with_context(|| format!("{}: brain cannot compare that path", folder.display()))
}

impl Index {
    /// `held_elsewhere` for `folder`, outside the vault.
    pub fn held_elsewhere_outside(
        &self,
        folder: &Path,
        floor: &Floor,
    ) -> anyhow::Result<Vec<String>> {
        self.held_by_others(OUTSIDE, &key(folder)?, floor)
    }

    /// `refuse_shared_id` for `folder`, outside the vault.
    pub fn refuse_shared_id_outside(&self, folder: &Path, floor: &Floor) -> anyhow::Result<()> {
        self.refuse_others(OUTSIDE, &key(folder)?, floor)
    }

    /// The person accepts `shown`, the floor they were shown for `folder`, outside the vault.
    pub fn accept_outside_floor(&self, folder: &Path, shown: &Floor) -> anyhow::Result<()> {
        self.refuse_shared_id_outside(folder, shown)?;
        let tx = self.conn.unchecked_transaction()?;
        record(&tx, OUTSIDE, &key(folder)?, shown)?;
        Ok(tx.commit()?)
    }
}

impl Store {
    /// The floor the person accepted for `folder`, outside the vault, whatever its file says now.
    pub fn accepted_outside_floor(&self, folder: &Path) -> anyhow::Result<Option<Floor>> {
        Ok(self
            .conn
            .query_row(
                "SELECT a.tier, a.providers, a.people, a.id FROM floor_paths p
                 JOIN floors_accepted a ON a.id = p.id
                 WHERE p.vault = ?1 AND p.folder = ?2",
                params![OUTSIDE, key(folder)?],
                |r| Ok(floor_of(r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?)
    }

    /// The floor in force for `folder`, outside the vault. A folder with no record and no floor
    /// file is open.
    pub fn outside_floor(&self, folder: &Path) -> anyhow::Result<Floor> {
        let accepted = self.accepted_outside_floor(folder)?;
        Ok(match read_file(folder) {
            None => accepted.unwrap_or_else(Floor::open),
            Some(file) => accepted
                .filter(|floor| file.floor.as_ref() == Some(floor))
                .unwrap_or_else(Floor::owner_only),
        })
    }
}
