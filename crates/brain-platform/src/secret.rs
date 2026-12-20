//! Secrets live in the system's own store, through this one interface: the Keychain on macOS, the
//! Credential Manager on Windows and the Secret Service on Linux. A release build never falls back
//! to a file: with no store, `store`, `load` and `forget` refuse with `ErrorKind::Unsupported` and
//! words that say what is missing, for create, join and status to show.
//!
//! Each system's store is one module below, behind the same three functions: `open`, `modifiers`
//! and `machine_id`. Everything above them (the account name, the test store, the errors) is
//! shared, so a system's module holds only what differs.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use keyring_core::{CredentialStore, Entry};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::dirs::Dirs;
use crate::fs::{Privacy, create_dir_private, remove, write_atomic};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as system;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as system;
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod none;
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
use none as system;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as system;

/// The service every item is kept under. The account name carries a hash of the data folder, so a
/// scratch `BRAIN_HOME` never reads the real seed.
pub const SERVICE: &str = "nz.omit.brain.sync";

/// Set to `1` in a debug build, secrets are kept in owner-only files under the system's temporary
/// folder instead of the system's store, so tests touch no person's real store. A release build
/// reads no such variable.
pub const TEST_SECRETS: &str = "BRAIN_TEST_SECRETS";

pub fn store(dirs: &Dirs, name: &str, secret: &[u8]) -> io::Result<()> {
    let account = account(dirs, name)?;
    match backend()? {
        Backend::File(dir) => {
            create_dir_private(&dir)?;
            write_atomic(&dir, Path::new(&account), secret, Privacy::Private)
        }
        Backend::System(store) => entry(&store, name, &account)?
            .set_secret(secret)
            .map_err(failed),
    }
}

pub fn load(dirs: &Dirs, name: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    let account = account(dirs, name)?;
    match backend()? {
        Backend::File(dir) => match std::fs::read(dir.join(&account)) {
            Ok(bytes) => Ok(Some(Zeroizing::new(bytes))),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        },
        Backend::System(store) => match entry(&store, name, &account)?.get_secret() {
            Ok(bytes) => Ok(Some(Zeroizing::new(bytes))),
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(e) => Err(failed(e)),
        },
    }
}

/// Forgets the item. One that is not there is forgotten already, so a wipe cut short runs again.
pub fn forget(dirs: &Dirs, name: &str) -> io::Result<()> {
    let account = account(dirs, name)?;
    match backend()? {
        Backend::File(dir) => remove(&dir.join(&account)),
        Backend::System(store) => match entry(&store, name, &account)?.delete_credential() {
            Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
            Err(e) => Err(failed(e)),
        },
    }
}

/// A hash of this machine's id. A seed whose stored hash is not this one was copied here. Where
/// the system gives no id, every such machine has one hash and a copy is not noticed
/// (`docs/limits.md`).
pub fn machine_hash() -> [u8; 32] {
    machine_hash_of(system::machine_id().as_deref())
}

/// The hash `machine_hash` gives for a machine id, or for none. The id is hashed under a domain of
/// brain's own, so the item never holds the id another program reads.
#[doc(hidden)]
pub fn machine_hash_of(id: Option<&[u8]>) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(b"brain machine v1\0");
    if let Some(id) = id {
        hash.update([1]);
        hash.update(id);
    } else {
        hash.update([0]);
    }
    hash.finalize().into()
}

enum Backend {
    File(PathBuf),
    System(Arc<CredentialStore>),
}

fn backend() -> io::Result<Backend> {
    choose(
        cfg!(debug_assertions),
        std::env::var_os(TEST_SECRETS).as_deref(),
        system::open,
    )
}

/// The test store only in a debug build that asks for it; otherwise the system's store, or a
/// refusal that names what is missing. Nothing falls back to a file.
fn choose(
    debug: bool,
    test_secrets: Option<&OsStr>,
    open: impl FnOnce() -> keyring_core::Result<Arc<CredentialStore>>,
) -> io::Result<Backend> {
    if debug && test_secrets == Some(OsStr::new("1")) {
        return Ok(Backend::File(
            std::env::temp_dir().join("brain-test-secrets"),
        ));
    }
    open().map(Backend::System).map_err(|e| {
        io::Error::new(
            ErrorKind::Unsupported,
            format!("{} ({e})", system::NO_STORE),
        )
    })
}

/// The item's account: the name, then a hash of the data folder as it is spelled, so a scratch
/// `BRAIN_HOME` keeps items of its own. The path is not made canonical: a folder that does not
/// exist yet would then name another account once it did.
fn account(dirs: &Dirs, name: &str) -> io::Result<String> {
    let plain = !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_');
    if !plain {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            format!("{name:?} is not a secret's name: one word of a to z, digits, - and _"),
        ));
    }
    let mut hash = Sha256::new();
    hash.update(b"brain secret account v1\0");
    hash.update(dirs.data.as_os_str().as_encoded_bytes());
    let hash: [u8; 32] = hash.finalize().into();
    let hex: String = hash[..16].iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!("{name}.{hex}"))
}

fn entry(store: &Arc<CredentialStore>, name: &str, account: &str) -> io::Result<Entry> {
    let label = format!("brain team sync: {name}");
    let mut modifiers: HashMap<&str, &str> = system::modifiers();
    if system::LABELS {
        modifiers.insert("label", &label);
    }
    Entry::new_in_store_with_modifiers(store, SERVICE, account, &modifiers).map_err(failed)
}

/// A store that is there but says no: locked, or a request it refused. The error names no secret:
/// keyring-core's errors hold the service and account at most.
fn failed(e: keyring_core::Error) -> io::Error {
    let kind = match e {
        keyring_core::Error::NoStorageAccess(_) => ErrorKind::PermissionDenied,
        keyring_core::Error::Invalid(..) | keyring_core::Error::TooLong(..) => {
            ErrorKind::InvalidInput
        }
        _ => ErrorKind::Other,
    };
    io::Error::new(kind, format!("the system's secret store: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none() -> keyring_core::Result<Arc<CredentialStore>> {
        Err(keyring_core::Error::NoDefaultStore)
    }

    #[test]
    fn a_release_build_with_no_secret_store_refuses() {
        let refused = choose(false, Some(OsStr::new("1")), none)
            .err()
            .expect("a release build kept a secret with no store");
        assert_eq!(refused.kind(), ErrorKind::Unsupported);
        assert!(refused.to_string().starts_with(system::NO_STORE));
    }

    #[test]
    fn a_debug_build_uses_the_file_only_when_asked() {
        assert!(choose(false, Some(OsStr::new("1")), none).is_err());
        assert!(choose(true, None, none).is_err());
        assert!(choose(true, Some(OsStr::new("yes")), none).is_err());
        assert!(matches!(
            choose(true, Some(OsStr::new("1")), none),
            Ok(Backend::File(_))
        ));
    }

    #[test]
    fn one_data_folder_spelled_one_way_is_one_account() {
        let a = Dirs::from_home(Path::new("/one"));
        let b = Dirs::from_home(Path::new("/two"));
        assert_eq!(account(&a, "keys").unwrap(), account(&a, "keys").unwrap());
        assert_ne!(account(&a, "keys").unwrap(), account(&b, "keys").unwrap());
        assert_ne!(account(&a, "keys").unwrap(), account(&a, "ticket").unwrap());
    }
}
