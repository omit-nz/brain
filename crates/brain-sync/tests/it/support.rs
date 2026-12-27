//! What the tests of `State` share.

use std::path::Path;

use brain_sync::state::{State, VaultFolder};
use brain_wire::Id;

pub const LOG: Id = Id([1; 16]);
pub const OTHER: Id = Id([2; 16]);
pub const FILE: Id = Id([3; 16]);
pub const FILE_2: Id = Id([4; 16]);

/// The folder at `path` of the vault `v`, which is at `root`.
pub fn at<'a>(root: &'a Path, path: &'a str) -> VaultFolder<'a> {
    VaultFolder {
        vault: "v",
        root,
        path: Path::new(path),
    }
}

pub fn open(dir: &Path) -> State {
    State::open(&dir.join("sync.db")).unwrap()
}
