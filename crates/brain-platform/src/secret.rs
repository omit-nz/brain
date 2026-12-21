//! Secrets live in the system's own store, through this one interface: the Keychain on macOS, the
//! Credential Manager on Windows and the Secret Service on Linux. A release build never falls back
//! to a file: with no store, `store` and `load` refuse.

use std::io;
use std::sync::Arc;

use keyring_core::{CredentialStore, Entry, Error};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::dirs::Dirs;

/// The service every item is kept under. The account name carries a hash of the data folder, so a
/// scratch `BRAIN_HOME` never reads the real seed.
pub const SERVICE: &str = "nz.omit.brain.sync";

/// This system's store, or why there is none.
fn system_store() -> io::Result<Arc<CredentialStore>> {
    #[cfg(target_os = "macos")]
    let made =
        apple_native_keyring_store::protected::Store::new().map(|s| s as Arc<CredentialStore>);
    #[cfg(windows)]
    let made = windows_native_keyring_store::Store::new().map(|s| s as Arc<CredentialStore>);
    #[cfg(target_os = "linux")]
    let made = zbus_secret_service_keyring_store::Store::new().map(|s| s as Arc<CredentialStore>);
    #[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
    let made: keyring_core::Result<Arc<CredentialStore>> = Err(Error::NotSupportedByStore(
        "no secret store on this system".into(),
    ));
    made.map_err(refused)
}

/// A store error as an `io::Error` a person can read. A secret's bytes are never in one.
fn refused(e: Error) -> io::Error {
    let kind = match e {
        Error::NoEntry => io::ErrorKind::NotFound,
        Error::NoStorageAccess(_) => io::ErrorKind::PermissionDenied,
        Error::NotSupportedByStore(_) => io::ErrorKind::Unsupported,
        _ => io::ErrorKind::Other,
    };
    let why = match &e {
        Error::BadEncoding(_) | Error::BadDataFormat(..) => "an item it could not read".into(),
        other => other.to_string(),
    };
    io::Error::new(kind, format!("the system's secret store: {why}"))
}

/// The item `name` of this data folder.
fn entry(dirs: &Dirs, name: &str) -> io::Result<Entry> {
    let folder: String = Sha256::digest(dirs.data.to_string_lossy().as_bytes())[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Entry::new_in_store(&system_store()?, SERVICE, &format!("{name}.{folder}")).map_err(refused)
}

pub fn store(dirs: &Dirs, name: &str, secret: &[u8]) -> io::Result<()> {
    entry(dirs, name)?.set_secret(secret).map_err(refused)
}

pub fn load(dirs: &Dirs, name: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    match entry(dirs, name)?.get_secret() {
        Ok(bytes) => Ok(Some(Zeroizing::new(bytes))),
        Err(Error::NoEntry) => Ok(None),
        Err(e) => Err(refused(e)),
    }
}

pub fn forget(dirs: &Dirs, name: &str) -> io::Result<()> {
    match entry(dirs, name)?.delete_credential() {
        Ok(()) | Err(Error::NoEntry) => Ok(()),
        Err(e) => Err(refused(e)),
    }
}

/// A hash of this machine's id. A seed whose stored hash is not this one was copied here.
pub fn machine_hash() -> [u8; 32] {
    todo!("Task 9")
}
