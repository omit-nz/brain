//! brain's own store: vaults, sources, a record per note, what the person told brain about it,
//! and its history. It is never rebuilt, so it syncs every commit and is copied before a migration.

use std::fmt;
use std::path::Path;

use rusqlite::Connection;

use crate::db::{self, Durability};
use crate::files;

pub const MIGRATIONS: &[&str] = &[include_str!("../migrations/store/0001_store.sql")];

/// The store does not exist yet: brain is still making it.
#[derive(Debug)]
pub struct Updating;

impl fmt::Display for Updating {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("brain is updating its record of your notes")
    }
}

impl std::error::Error for Updating {}

pub struct Store {
    #[allow(dead_code)]
    conn: Connection,
}

impl Store {
    /// Opens the store in `data`. Only the upgrade and setup make one, so a missing store is
    /// `Updating`, and nothing is made.
    pub fn open(data: &Path) -> anyhow::Result<Store> {
        let conn = db::open_existing(&data.join(files::STORE), MIGRATIONS, Durability::Full)?
            .ok_or(Updating)?;
        Ok(Store { conn })
    }
}
