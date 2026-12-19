//! Secrets live in the system's own store, through this one interface: the Keychain on macOS, the
//! Credential Manager on Windows and the Secret Service on Linux. A release build never falls back
//! to a file: with no store, `store` and `load` refuse.

use std::io;

use zeroize::Zeroizing;

use crate::dirs::Dirs;

/// The service every item is kept under. The account name carries a hash of the data folder, so a
/// scratch `BRAIN_HOME` never reads the real seed.
pub const SERVICE: &str = "nz.omit.brain.sync";

pub fn store(dirs: &Dirs, name: &str, secret: &[u8]) -> io::Result<()> {
    let _ = (dirs, name, secret);
    todo!("Task 9")
}

pub fn load(dirs: &Dirs, name: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    let _ = (dirs, name);
    todo!("Task 9")
}

pub fn forget(dirs: &Dirs, name: &str) -> io::Result<()> {
    let _ = (dirs, name);
    todo!("Task 9")
}

/// A hash of this machine's id. A seed whose stored hash is not this one was copied here.
pub fn machine_hash() -> [u8; 32] {
    todo!("Task 9")
}
