mod fold;
mod invariants;
mod names;
mod verbs;
mod wakes;

use std::path::Path;

use brain_index::db::{self, Durability};
use brain_index::files;
use brain_platform::fs::{Privacy, write_atomic};
use brain_work::{Names, Work};
use tempfile::TempDir;

/// No list of names, for the tests that are not about one.
struct AnyName;

impl Names for AnyName {
    fn refuse(&self, _: &[&str]) -> anyhow::Result<()> {
        Ok(())
    }
}

fn open(data: &Path) -> anyhow::Result<Work> {
    Work::open_in(data, Box::new(AnyName))
}

/// A data folder a writer has made: `brain.db` with the notes and the work, and `brain.made`.
fn data() -> TempDir {
    data_with(brain_work::BRAIN_WORK_MIGRATIONS)
}

/// `data`, with the work as the steps of `work` leave it.
fn data_with(work: &db::Migrations) -> TempDir {
    let dir = TempDir::new().unwrap();
    for migrations in [brain_index::store::MIGRATIONS, work] {
        let brain = dir.path().join(files::BRAIN);
        drop(db::open(&brain, migrations, Durability::Full).unwrap());
    }
    let made = Path::new(files::BRAIN_MADE);
    write_atomic(dir.path(), made, b"", Privacy::Private).unwrap();
    dir
}
