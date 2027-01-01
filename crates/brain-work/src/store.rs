//! The work namespace of `brain.db`.

use std::path::Path;
use std::time::Duration;

use brain_index::db::{self, Durability};
use brain_index::files;
use rusqlite::Connection;

/// The work namespace of `files::BRAIN`.
pub const BRAIN_WORK_MIGRATIONS: &db::Migrations = &db::Migrations {
    namespace: "work",
    steps: &[
        (
            "0001_work",
            include_str!("../migrations/brain_work/0001_work.sql"),
        ),
        (
            "0002_waits",
            include_str!("../migrations/brain_work/0002_waits.sql"),
        ),
        (
            "0003_wakes_late",
            include_str!("../migrations/brain_work/0003_wakes_late.sql"),
        ),
    ],
};

/// How long a change waits for another, as a writer's open does.
const BUSY: Duration = Duration::from_secs(5);

pub struct Work {
    conn: Connection,
}

impl Work {
    /// Never made here: until a writer has made the store, `store::Updating`.
    pub fn open_in(data: &Path) -> anyhow::Result<Work> {
        let conn = db::open_made(
            data,
            files::BRAIN,
            BRAIN_WORK_MIGRATIONS,
            Durability::Full,
            BUSY,
        )?;
        Ok(Work { conn })
    }

    pub fn conn(&mut self) -> &mut Connection {
        &mut self.conn
    }
}
