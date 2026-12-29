//! Variables that tests set to stand in for what brain runs or how long it waits.

use std::ffi::OsString;

/// The variable `name`, read in a debug build only: a release build gives none, so no installed
/// brain can be told by its environment to run something else.
pub fn var(name: &str) -> Option<OsString> {
    if cfg!(debug_assertions) {
        std::env::var_os(name)
    } else {
        None
    }
}
