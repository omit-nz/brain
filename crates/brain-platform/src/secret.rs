//! Secrets live in the system's own store, through this one interface: the Keychain on macOS, the
//! Credential Manager on Windows and the Secret Service on Linux. A release build never falls back
//! to a file: with no store, `store` and `load` refuse.

use std::io;

use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::dirs::Dirs;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as system;

/// The service every item is kept under. The account name carries a hash of the data folder, so a
/// scratch `BRAIN_HOME` never reads the real seed.
pub const SERVICE: &str = "nz.omit.brain.sync";

pub fn store(dirs: &Dirs, name: &str, secret: &[u8]) -> io::Result<()> {
    system::store(&account(dirs, name), secret)
}

pub fn load(dirs: &Dirs, name: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    system::load(&account(dirs, name))
}

pub fn forget(dirs: &Dirs, name: &str) -> io::Result<()> {
    system::forget(&account(dirs, name))
}

/// A hash of this machine's id. A seed whose stored hash is not this one was copied here.
pub fn machine_hash() -> [u8; 32] {
    system::machine_hash()
}

/// The data folder's hash and the item's name. The folder is resolved, so every spelling of it
/// names the same items.
fn account(dirs: &Dirs, name: &str) -> String {
    let data = dirs
        .data
        .canonicalize()
        .unwrap_or_else(|_| dirs.data.clone());
    let folder = Sha256::digest(data.as_os_str().as_encoded_bytes());
    let folder: String = folder[..16].iter().map(|b| format!("{b:02x}")).collect();
    format!("{folder}/{name}")
}

#[cfg(not(target_os = "macos"))]
mod system {
    use std::io;

    use zeroize::Zeroizing;

    pub(super) fn store(_account: &str, _secret: &[u8]) -> io::Result<()> {
        todo!("Task 9")
    }

    pub(super) fn load(_account: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        todo!("Task 9")
    }

    pub(super) fn forget(_account: &str) -> io::Result<()> {
        todo!("Task 9")
    }

    pub(super) fn machine_hash() -> [u8; 32] {
        todo!("Task 9")
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use std::path::{Path, PathBuf};

    use super::account;
    use crate::dirs::Dirs;

    #[test]
    fn one_folder_has_one_account_however_it_is_spelled() {
        let of = |data: &str| {
            let mut dirs = Dirs::from_home(Path::new("/"));
            dirs.data = PathBuf::from(data);
            account(&dirs, "seed")
        };
        let plain = of("/private/tmp");
        for spelled in ["/tmp", "/private//tmp", "/private/./tmp", "/private/tmp/"] {
            assert_eq!(of(spelled), plain, "{spelled}");
        }
        assert_ne!(of("/private/var"), plain);
    }
}
