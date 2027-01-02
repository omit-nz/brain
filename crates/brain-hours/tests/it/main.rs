mod classify;
mod directory;
mod fold;
mod legacy;
mod lines;
mod spans;
mod store;

use std::path::Path;

use brain_index::db::{self, Durability};
use brain_index::files;
use brain_platform::fs::{Privacy, write_atomic};
use tempfile::TempDir;

/// A data folder a writer has made: `brain.db` with the notes and the hours, and `brain.made`.
fn data() -> TempDir {
    let dir = TempDir::new().unwrap();
    for migrations in [
        brain_index::store::MIGRATIONS,
        brain_hours::BRAIN_HOURS_MIGRATIONS,
    ] {
        let brain = dir.path().join(files::BRAIN);
        drop(db::open(&brain, migrations, Durability::Full).unwrap());
    }
    let made = Path::new(files::BRAIN_MADE);
    write_atomic(dir.path(), made, b"", Privacy::Private).unwrap();
    dir
}
