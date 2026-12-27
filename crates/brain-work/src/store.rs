//! `work.db`: the graph's tables and the write door's log, in a file of their own. An older brain
//! refuses a file a newer one has migrated, so none of the files it knows is touched.

use std::fs;
use std::path::Path;
use std::time::Duration;

use anyhow::Context;
use brain_index::db::{self, Durability};
use brain_index::records;
use brain_index::store::{Kept, Restored};
use jiff::Timestamp;
use jiff::civil::Date;
use rusqlite::Connection;

pub const FILE: &str = "work.db";

pub const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/0001_meta.sql"),
    records::TABLES,
    include_str!("../migrations/0002_work.sql"),
    include_str!("../migrations/0003_wakes.sql"),
    include_str!("../migrations/0004_late.sql"),
    include_str!("../migrations/0005_waits.sql"),
    include_str!("../migrations/0006_soon.sql"),
];

/// It cannot be rebuilt from anything, so it is copied and comes back as the store is.
const KEPT: Kept = Kept {
    file: FILE,
    copies: "work-copies",
    migrations: MIGRATIONS,
};

/// Makes today's copy of the graph in `work-copies/`, when there is a graph and none made today.
pub fn copy_today(data: &Path, today: Date) -> anyhow::Result<bool> {
    if !data.join(FILE).is_file() {
        return Ok(false);
    }
    let open = || db::open_current(&data.join(FILE), MIGRATIONS, BUSY);
    KEPT.copy_today(data, today, open)
        .context("copying the work graph")
}

/// The unreadable graphs set aside in `data`, by name.
pub fn set_aside(data: &Path) -> Vec<String> {
    KEPT.set_aside(data)
}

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
    /// The id of the vault whose rooms a write names, '' when it is not known.
    pub(crate) vault: String,
}

impl Work {
    /// Makes the file, or brings it up to date. One that cannot be read whole is set aside, and one
    /// that is lost comes back from its newest copy: what became of it then, when there were any
    /// copies. Only the holder of `writer.lock` calls it.
    pub fn make_in(data: &Path, now: Timestamp) -> anyhow::Result<Option<Restored>> {
        let path = data.join(FILE);
        // One cut to nothing holds nothing, so it is lost.
        if fs::metadata(&path).is_ok_and(|m| m.len() == 0) {
            db::clear(&path)?;
        }
        KEPT.move_unreadable_aside(data, now)?;
        let copied = || fs::read_dir(data.join(KEPT.copies)).is_ok_and(|mut d| d.next().is_some());
        let restored = (!path.is_file() && copied())
            .then(|| KEPT.restore(data, |_, _| Ok(())))
            .transpose()?;
        db::open(&path, MIGRATIONS, Durability::Full)?;
        Ok(restored)
    }

    /// Never made here: until a writer has made the file, `store::Updating`.
    pub fn open_in(data: &Path, names: Box<dyn Names + Send>) -> anyhow::Result<Work> {
        let conn = db::open_current(&data.join(FILE), MIGRATIONS, BUSY)?;
        Ok(Work {
            conn,
            names,
            vault: String::new(),
        })
    }

    /// The graph, with the rooms its writes name taken to be in the vault `id`.
    pub fn in_vault(self, id: String) -> Work {
        Work { vault: id, ..self }
    }

    pub fn vault(&self) -> &str {
        &self.vault
    }

    /// To read from. No verb takes it.
    pub fn conn(&self) -> &Connection {
        &self.conn
    }
}
