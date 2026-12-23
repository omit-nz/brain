//! The floors of folders outside the vault that brain shows a model the text of: a memory index
//! the person named. A floor file there is only a request, as in the vault: the person accepts it
//! at a terminal and the record holds. A file deleted since leaves the record in force, and one
//! that asks for anything but the record reads as owner only, within the lists of the record. A
//! folder in the vault that its walk passes over is one of these, since no pass sees its file.

use std::path::Path;

use anyhow::Context;
use brain_note::floor::{Floor, strictest};
use brain_note::norm::normalise;
use rusqlite::{OptionalExtension, params};

use crate::Index;
use crate::floors::{Drift, asked, floor_of, read_file, record};
use crate::store::Store;

/// The vault column of a record about a folder outside every vault.
const OUTSIDE: &str = "";

/// One key for a folder however its path is written, from the folder brain is run in too.
fn key(folder: &Path) -> anyhow::Result<String> {
    normalise(&std::path::absolute(folder)?)
        .with_context(|| format!("{}: brain cannot compare that path", folder.display()))
}

/// The floor `folder`'s file asks for, outside the vault, read as `outside_floor` reads it: what
/// the person is shown before they accept it.
pub fn outside_floor_file(folder: &Path) -> anyhow::Result<Floor> {
    asked(read_file(folder).context("no floor file there")?)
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
        if !self.floors {
            return Ok(());
        }
        self.refuse_shared_id_outside(folder, shown)?;
        let tx = self.conn.unchecked_transaction()?;
        record(&tx, OUTSIDE, &key(folder)?, shown, false)?;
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

    /// Every floor the person accepted for a folder outside the vault, whichever it is.
    pub fn accepted_outside_floors(&self) -> anyhow::Result<Vec<Floor>> {
        let mut st = self.conn.prepare(
            "SELECT a.tier, a.providers, a.people, a.id FROM floor_paths p
             JOIN floors_accepted a ON a.id = p.id WHERE p.vault = ?1",
        )?;
        let rows = st.query_map([OUTSIDE], |r| {
            Ok(floor_of(r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The floor in force for `folder`, outside the vault, and how its file has come apart from
    /// what the person accepted, where it has. A folder with no record and no floor file is open.
    pub fn outside_floor(&self, folder: &Path) -> anyhow::Result<(Floor, Option<Drift>)> {
        let accepted = self.accepted_outside_floor(folder)?;
        let drift = match read_file(folder).map(|file| file.floor) {
            None => accepted.as_ref().map(|_| Drift::Removed),
            Some(None) => Some(Drift::Unreadable),
            Some(Some(file)) => match &accepted {
                None => Some(Drift::Unaccepted),
                Some(floor) => (file != *floor).then_some(Drift::Changed),
            },
        };
        let floor = match drift {
            None | Some(Drift::Removed) => accepted.unwrap_or_else(Floor::open),
            // Never looser than what was accepted, whose lists still hold.
            Some(_) => strictest(&accepted.unwrap_or_default(), &Floor::owner_only()),
        };
        Ok((floor, drift))
    }
}
