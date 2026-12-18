//! Secrets live in the system's own store, through this one interface: the Keychain on macOS, the
//! Credential Manager on Windows and the Secret Service on Linux. A release build never falls back
//! to a file: with no store, `store` and `load` refuse.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fmt::Write;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use keyring_core::{CredentialStore, Entry, Error};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::clock::{Clock, SystemClock};
use crate::dirs::Dirs;
use crate::fs::{Privacy, create_dir_private, remove, write_atomic};

/// The service every item is kept under. The account name carries a hash of the data folder, so a
/// scratch `BRAIN_HOME` never reads the real seed.
pub const SERVICE: &str = "nz.omit.brain.sync";

pub fn store(dirs: &Dirs, name: &str, secret: &[u8]) -> io::Result<()> {
    match place()? {
        Backing::Files => {
            create_dir_private(&dirs.data)?;
            write_atomic(&dirs.data, &file(dirs, name), secret, Privacy::Private)
        }
        Backing::System(store) => entry(&store, dirs, name)?
            .set_secret(secret)
            .map_err(refused),
    }
}

pub fn load(dirs: &Dirs, name: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    match place()? {
        Backing::Files => match std::fs::read(dirs.data.join(file(dirs, name))) {
            Ok(secret) => Ok(Some(Zeroizing::new(secret))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        },
        Backing::System(store) => match entry(&store, dirs, name)?.get_secret() {
            Ok(secret) => Ok(Some(Zeroizing::new(secret))),
            Err(Error::NoEntry) => Ok(None),
            Err(e) => Err(refused(e)),
        },
    }
}

pub fn forget(dirs: &Dirs, name: &str) -> io::Result<()> {
    match place()? {
        Backing::Files => remove(&dirs.data.join(file(dirs, name))),
        Backing::System(store) => match entry(&store, dirs, name)?.delete_credential() {
            Ok(()) | Err(Error::NoEntry) => Ok(()),
            Err(e) => Err(refused(e)),
        },
    }
}

/// A hash of this machine's id. A seed whose stored hash is not this one was copied here. Where the
/// id cannot be read, the hash is new each time, so no stored seed passes for this machine's.
pub fn machine_hash() -> [u8; 32] {
    let id = machine_id().unwrap_or_else(|| {
        format!("unread {} {:?}", std::process::id(), SystemClock.now()).into_bytes()
    });
    Sha256::new()
        .chain_update(b"brain machine v1\0")
        .chain_update(id)
        .finalize()
        .into()
}

#[cfg(target_os = "macos")]
fn machine_id() -> Option<Vec<u8>> {
    #[repr(C)]
    struct Timespec {
        seconds: std::ffi::c_long,
        nanoseconds: std::ffi::c_long,
    }
    unsafe extern "C" {
        fn gethostuuid(id: *mut u8, wait: *const Timespec) -> std::ffi::c_int;
    }
    let mut id = [0u8; 16];
    let wait = Timespec {
        seconds: 5,
        nanoseconds: 0,
    };
    // SAFETY: `id` is the 16 bytes of a uuid_t and `wait` is a timespec, both live for the call.
    (unsafe { gethostuuid(id.as_mut_ptr(), &wait) } == 0).then(|| id.to_vec())
}

#[cfg(target_os = "linux")]
fn machine_id() -> Option<Vec<u8>> {
    ["/etc/machine-id", "/var/lib/dbus/machine-id"]
        .iter()
        .filter_map(|path| std::fs::read(path).ok())
        .find(|id| !id.trim_ascii().is_empty())
}

#[cfg(windows)]
fn machine_id() -> Option<Vec<u8>> {
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};

    let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain([0]).collect() };
    let key = wide("SOFTWARE\\Microsoft\\Cryptography");
    let value = wide("MachineGuid");
    let mut id = [0u8; 128];
    let mut len = id.len() as u32;
    // SAFETY: both names end in a nul, and `len` is the size of `id` in bytes.
    let code = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            id.as_mut_ptr().cast(),
            &mut len,
        )
    };
    (code == 0).then(|| id[..len as usize].to_vec())
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn machine_id() -> Option<Vec<u8>> {
    None
}

enum Backing<S> {
    Files,
    System(S),
}

/// A debug build with `BRAIN_TEST_SECRETS=1` keeps owner-only files, so a test never reaches the
/// person's own store. Every other build has the system's store or nothing.
fn backing<S>(
    debug: bool,
    asked: Option<&OsStr>,
    system: impl FnOnce() -> io::Result<S>,
) -> io::Result<Backing<S>> {
    if debug && asked.is_some_and(|v| v == "1") {
        return Ok(Backing::Files);
    }
    system().map(Backing::System)
}

fn place() -> io::Result<Backing<Arc<CredentialStore>>> {
    let asked = cfg!(debug_assertions)
        .then(|| std::env::var_os("BRAIN_TEST_SECRETS"))
        .flatten();
    backing(cfg!(debug_assertions), asked.as_deref(), system)
}

/// The data protection keychain, which never syncs to iCloud here.
#[cfg(target_os = "macos")]
fn system() -> io::Result<Arc<CredentialStore>> {
    use apple_native_keyring_store::protected::Store;
    let store: Arc<CredentialStore> =
        Store::new_with_configuration(&HashMap::from([("cloud-sync", "false")]))
            .map_err(refused)?;
    Ok(store)
}

/// After first unlock, because the daemon reads while the screen is locked.
#[cfg(target_os = "macos")]
const SETTINGS: &[(&str, &str)] = &[("access-policy", "after-first-unlock-this-device-only")];

#[cfg(windows)]
fn system() -> io::Result<Arc<CredentialStore>> {
    let store: Arc<CredentialStore> =
        windows_native_keyring_store::Store::new().map_err(refused)?;
    Ok(store)
}

/// The crate's own default roams with a domain profile.
#[cfg(windows)]
const SETTINGS: &[(&str, &str)] = &[("persistence", "Local")];

#[cfg(target_os = "linux")]
fn system() -> io::Result<Arc<CredentialStore>> {
    let store: Arc<CredentialStore> =
        zbus_secret_service_keyring_store::Store::new().map_err(refused)?;
    Ok(store)
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn system() -> io::Result<Arc<CredentialStore>> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "this computer has no secret store brain can use",
    ))
}

#[cfg(not(any(target_os = "macos", windows)))]
const SETTINGS: &[(&str, &str)] = &[];

fn entry(store: &Arc<CredentialStore>, dirs: &Dirs, name: &str) -> io::Result<Entry> {
    let settings: HashMap<&str, &str> = SETTINGS.iter().copied().collect();
    Entry::new_in_store_with_modifiers(store, SERVICE, &account(dirs, name), &settings)
        .map_err(refused)
}

fn account(dirs: &Dirs, name: &str) -> String {
    let mut account = format!("{name}.");
    for byte in Sha256::digest(dirs.data.as_os_str().as_encoded_bytes()) {
        let _ = write!(account, "{byte:02x}");
    }
    account
}

fn file(dirs: &Dirs, name: &str) -> PathBuf {
    PathBuf::from("test-secrets").join(account(dirs, name))
}

fn refused(e: Error) -> io::Error {
    io::Error::other(format!("the secret store refused: {e}"))
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::io;

    use super::{Backing, backing};

    #[test]
    fn a_release_build_with_no_secret_store_refuses() {
        let asked = Some(OsStr::new("1"));
        let none = || Err::<(), _>(io::Error::other("no secret store"));

        assert!(backing(false, asked, none).is_err());
        assert!(matches!(
            backing(false, asked, || Ok(())),
            Ok(Backing::System(()))
        ));
        assert!(matches!(backing(true, asked, none), Ok(Backing::Files)));
        assert!(backing(true, None, none).is_err());
        assert!(backing(true, Some(OsStr::new("0")), none).is_err());
    }
}
