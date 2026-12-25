//! `work.db`: the graph's tables and the write door's log, in a file of their own. An older brain
//! refuses a file a newer one has migrated, so none of the files it knows is touched.

use std::path::Path;
use std::time::Duration;

use brain_index::db::{self, Durability};
use brain_index::records;
use rusqlite::Connection;

pub const FILE: &str = "work.db";

pub const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/0001_meta.sql"),
    records::TABLES,
    include_str!("../migrations/0002_work.sql"),
    include_str!("../migrations/0003_wakes.sql"),
];

/// How long a change waits for another, as a writer's open does.
const BUSY: Duration = Duration::from_secs(5);

/// The names the graph must never hold. The lists are the caller's to read.
pub trait Names {
    /// Refuses when anything in `said` holds a listed name, or when that cannot be told. The
    /// refusal does not repeat the name.
    fn refuse(&self, said: &[&str]) -> anyhow::Result<()>;
}

/// The graph to write to. Every verb takes one, so none can be called without the names it may
/// not store.
pub struct Work {
    pub(crate) conn: Connection,
    pub(crate) names: Box<dyn Names + Send>,
}

impl Work {
    /// Makes the file, or brings it up to date. Only the holder of `writer.lock` calls it.
    pub fn make_in(data: &Path) -> anyhow::Result<()> {
        db::open(&data.join(FILE), MIGRATIONS, Durability::Full)?;
        Ok(())
    }

    /// Never made here: until a writer has made the file, `store::Updating`.
    pub fn open_in(data: &Path, names: Box<dyn Names + Send>) -> anyhow::Result<Work> {
        let conn = db::open_current(&data.join(FILE), MIGRATIONS, BUSY)?;
        Ok(Work { conn, names })
    }

    /// To read from. No verb takes it.
    pub fn conn(&self) -> &Connection {
        &self.conn
    }
}
