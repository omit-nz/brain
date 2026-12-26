mod copies;
mod guesses;
mod invariants;
mod names;
mod verbs;

use std::path::Path;

use brain_work::{Names, Work};
use tempfile::TempDir;

/// No list: any name may be stored.
struct AnyName;

impl Names for AnyName {
    fn refuse(&self, _: &[&str]) -> anyhow::Result<()> {
        Ok(())
    }
}

fn open(data: &Path) -> anyhow::Result<Work> {
    Work::open_in(data, Box::new(AnyName))
}

/// A data folder a writer has made the work in.
fn data() -> TempDir {
    let dir = TempDir::new().unwrap();
    Work::make_in(dir.path(), jiff::Timestamp::UNIX_EPOCH).unwrap();
    dir
}
