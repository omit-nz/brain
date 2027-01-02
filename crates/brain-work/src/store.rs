//! The work namespace of `brain.db`.

use std::path::Path;
use std::time::Duration;

use brain_index::db::{self, Durability};
use brain_index::{files, fold};
use rusqlite::Connection;

/// The steps brain 0.14.1 ran on its `work.db`, their SQL frozen as that release shipped it.
const LEGACY_WORK_MIGRATIONS: &db::Migrations = &db::Migrations {
    namespace: "work",
    steps: &[
        ("0001_meta", include_str!("../migrations/0001_meta.sql")),
        (
            "0002_batches",
            include_str!("../migrations/0002_batches.sql"),
        ),
        ("0003_work", include_str!("../migrations/0003_work.sql")),
        ("0004_wakes", include_str!("../migrations/0004_wakes.sql")),
        ("0005_late", include_str!("../migrations/0005_late.sql")),
        ("0006_waits", include_str!("../migrations/0006_waits.sql")),
    ],
};

/// What `brain.db` takes of the work graph of a release before it. Only the work graph writes the
/// write door's log, so its `batches` and `changes` come with it.
pub const LEGACY: fold::Legacy<'static> = fold::Legacy {
    file: files::WORK,
    steps: LEGACY_WORK_MIGRATIONS,
    copies: Some(files::WORK_COPIES),
    made: None,
    tables: &[
        // Which late posts went to an owner.
        ("meta", "meta"),
        ("batches", "batches"),
        ("changes", "changes"),
        ("work_pools", "work_pools"),
        ("work_nodes", "work_nodes"),
        ("work_edges", "work_edges"),
        ("work_moves", "work_moves"),
        ("work_clears", "work_clears"),
        ("work_wakes", "work_wakes"),
        ("work_late_posts", "work_late_posts"),
        ("work_late", "work_late"),
    ],
};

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
    /// Never made here: until a writer has made the store, `store::Updating`.
    pub fn open_in(data: &Path, names: Box<dyn Names + Send>) -> anyhow::Result<Work> {
        let conn = db::open_made(
            data,
            files::BRAIN,
            BRAIN_WORK_MIGRATIONS,
            Durability::Full,
            BUSY,
        )?;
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

    /// To read from, to note or let go of a held follow-up's post, and to note a wake's. No verb
    /// takes it.
    pub fn conn(&self) -> &Connection {
        &self.conn
    }
}
