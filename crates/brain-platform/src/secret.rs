//! Secrets live in the system's own store, through this one interface: the login keychain on
//! macOS, the Credential Manager on Windows and the Secret Service on Linux. A release build never
//! falls back to a file: with no store, `store_in`, `load_in` and `forget_in` refuse.

use std::collections::HashMap;
use std::io;
use std::sync::Arc;

use keyring_core::{CredentialStore, Entry, Error};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::dirs::Dirs;

/// The service sync's items will be kept under, in a later release: named here so a feed's item
/// never takes it. The account name carries a hash of the data folder, so a scratch `BRAIN_HOME`
/// never reads the real one.
pub const SERVICE: &str = "nz.omit.brain.sync";

/// The service a feed's keys are kept under, apart from sync's, so neither can read or replace
/// the other's item, even under the same name.
pub const FEED_SERVICE: &str = "nz.omit.brain.feed";

/// Which of brain's services an item lives under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Service {
    Sync,
    Feed,
}

impl Service {
    pub fn name(self) -> &'static str {
        match self {
            Service::Sync => SERVICE,
            Service::Feed => FEED_SERVICE,
        }
    }
}

/// This system's store, or why there is none.
fn system_store() -> io::Result<Arc<CredentialStore>> {
    #[cfg(target_os = "macos")]
    let made =
        apple_native_keyring_store::keychain::Store::new().map(|s| s as Arc<CredentialStore>);
    #[cfg(windows)]
    let made = windows_native_keyring_store::Store::new().map(|s| s as Arc<CredentialStore>);
    #[cfg(target_os = "linux")]
    let made = zbus_secret_service_keyring_store::Store::new().map(|s| s as Arc<CredentialStore>);
    #[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
    let made: keyring_core::Result<Arc<CredentialStore>> = Err(Error::NotSupportedByStore(
        "no secret store on this system".into(),
    ));
    made.map_err(unopened)
}

/// A store that would not open is one brain cannot use, whatever the store crate calls it: a Linux
/// with no Secret Service answers with a platform failure. A denial stays a denial, though none
/// of the store crates brain locks answers one at open.
fn unopened(e: Error) -> io::Error {
    let refused = refused(e);
    match refused.kind() {
        io::ErrorKind::PermissionDenied => refused,
        _ => io::Error::new(io::ErrorKind::Unsupported, refused),
    }
}

/// A store error as an `io::Error` a person can read. A secret's bytes are never in one.
fn refused(e: Error) -> io::Error {
    let kind = match e {
        Error::NoEntry => io::ErrorKind::NotFound,
        Error::NoStorageAccess(_) => io::ErrorKind::PermissionDenied,
        Error::NotSupportedByStore(_) => io::ErrorKind::Unsupported,
        Error::BadEncoding(_) | Error::BadDataFormat(..) => io::ErrorKind::InvalidData,
        _ => io::ErrorKind::Other,
    };
    let why = match &e {
        Error::BadEncoding(_) | Error::BadDataFormat(..) => "an item it could not read".into(),
        other => other.to_string(),
    };
    io::Error::new(kind, format!("the system's secret store: {why}"))
}

/// What brain asks of an item when it writes one, on top of the store crate's defaults.
type Modifiers = HashMap<&'static str, &'static str>;

/// The account of the item `name` of this data folder, which tells it from another brain's.
pub fn account(dirs: &Dirs, name: &str) -> String {
    let folder: String = Sha256::digest(dirs.data.to_string_lossy().as_bytes())[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("{name}.{folder}")
}

/// The item `name` of this data folder under `service`, in `store`, made with `modifiers`.
fn entry(
    store: &Arc<CredentialStore>,
    service: Service,
    dirs: &Dirs,
    name: &str,
    modifiers: &Modifiers,
) -> io::Result<Entry> {
    let user = account(dirs, name);
    // A store that takes no modifiers, such as the tests' mock, refuses even an empty set.
    let made = if modifiers.is_empty() {
        Entry::new_in_store(store, service.name(), &user)
    } else {
        Entry::new_in_store_with_modifiers(store, service.name(), &user, modifiers)
    };
    made.map_err(refused)
}

/// The item `name` in this system's store. Windows keeps an item as the store crate's default,
/// Enterprise, which can roam with a domain profile to other computers; these are this computer's
/// secrets, so Local. It is set when an item is written, and only for the system's own store.
fn system_entry(service: Service, dirs: &Dirs, name: &str) -> io::Result<Entry> {
    #[cfg(windows)]
    let modifiers = Modifiers::from([("persistence", "Local")]);
    #[cfg(not(windows))]
    let modifiers = Modifiers::new();
    entry(&system_store()?, service, dirs, name, &modifiers)
}

fn set(e: &Entry, secret: &[u8]) -> io::Result<()> {
    e.set_secret(secret).map_err(refused)
}

fn get(e: &Entry) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    match e.get_secret() {
        Ok(bytes) => Ok(Some(Zeroizing::new(bytes))),
        Err(Error::NoEntry) => Ok(None),
        Err(e) => Err(refused(e)),
    }
}

/// `true` when there was an item and it is gone now.
fn delete(e: &Entry) -> io::Result<bool> {
    match e.delete_credential() {
        Ok(()) => Ok(true),
        Err(Error::NoEntry) => Ok(false),
        Err(e) => Err(refused(e)),
    }
}

pub fn store_in(service: Service, dirs: &Dirs, name: &str, secret: &[u8]) -> io::Result<()> {
    set(&system_entry(service, dirs, name)?, secret)
}

pub fn load_in(
    service: Service,
    dirs: &Dirs,
    name: &str,
) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    get(&system_entry(service, dirs, name)?)
}

pub fn forget_in(service: Service, dirs: &Dirs, name: &str) -> io::Result<bool> {
    delete(&system_entry(service, dirs, name)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs() -> Dirs {
        Dirs::from_home(std::path::Path::new("/nowhere/brain-home"))
    }

    /// Only an item that is there and cannot be read lets a connect go on and replace it.
    #[test]
    fn an_item_that_cannot_be_read_is_told_from_a_store_that_failed() {
        let e = refused(Error::BadEncoding(vec![0]));
        assert_eq!(e.kind(), io::ErrorKind::InvalidData);
        let e = refused(Error::PlatformFailure("no logon session".into()));
        assert_eq!(e.kind(), io::ErrorKind::Other);
    }

    #[test]
    fn a_store_that_will_not_open_is_one_brain_cannot_use() {
        let e = unopened(Error::PlatformFailure("no secret service".into()));
        assert_eq!(e.kind(), io::ErrorKind::Unsupported);
        assert!(e.to_string().contains("no secret service"), "{e}");
    }

    #[test]
    fn a_store_denied_at_open_stays_denied() {
        let e = unopened(Error::NoStorageAccess("locked".into()));
        assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
    }

    /// With no session bus there is no Secret Service, and the system's store is one brain cannot
    /// use. Run again in a process of its own, so no other test sees the address.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_linux_with_no_secret_service_has_a_store_brain_cannot_use() {
        const NOWHERE: &str = "unix:path=/nowhere/brain-no-bus";
        if std::env::var("DBUS_SESSION_BUS_ADDRESS").is_ok_and(|a| a == NOWHERE) {
            let e = system_store()
                .map(|_| ())
                .expect_err("a store opened with no bus");
            assert_eq!(e.kind(), io::ErrorKind::Unsupported, "{e}");
            return;
        }
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "secret::tests::a_linux_with_no_secret_service_has_a_store_brain_cannot_use",
            ])
            .env("DBUS_SESSION_BUS_ADDRESS", NOWHERE)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        // A name that matched no test would also succeed.
        assert!(out.status.success() && said.contains("1 passed"), "{said}");
    }

    #[test]
    fn feed_and_sync_never_read_each_other() {
        let store: Arc<CredentialStore> = keyring_core::mock::Store::new().unwrap();
        let d = dirs();
        let at = |service| entry(&store, service, &d, "same-name", &Modifiers::new()).unwrap();
        set(&at(Service::Feed), b"feed secret").unwrap();
        assert_eq!(
            get(&at(Service::Sync)).unwrap(),
            None,
            "sync read the feed's item"
        );
        set(&at(Service::Sync), b"sync secret").unwrap();
        assert_eq!(
            get(&at(Service::Feed)).unwrap().unwrap().as_slice(),
            b"feed secret"
        );
        assert!(delete(&at(Service::Sync)).unwrap());
        assert!(!delete(&at(Service::Sync)).unwrap(), "nothing was there");
        assert_eq!(
            get(&at(Service::Feed)).unwrap().unwrap().as_slice(),
            b"feed secret"
        );
        assert_ne!(Service::Feed.name(), Service::Sync.name());
        assert_eq!(Service::Sync.name(), SERVICE);
    }

    /// Against the real Credential Manager: an item brain writes stays on this computer.
    #[cfg(windows)]
    #[test]
    fn a_windows_item_stays_on_this_computer() {
        let home = tempfile::tempdir().unwrap();
        let d = Dirs::from_home(home.path());
        let e = system_entry(Service::Feed, &d, "persistence-test").unwrap();
        set(&e, b"not a real key").unwrap();
        let persistence = e.get_attributes().map(|a| a.get("persistence").cloned());
        delete(&e).unwrap();
        assert_eq!(persistence.unwrap().as_deref(), Some("Local"));
    }

    #[test]
    fn each_brain_home_has_its_own_item() {
        let store: Arc<CredentialStore> = keyring_core::mock::Store::new().unwrap();
        let real = dirs();
        let scratch = Dirs::from_home(std::path::Path::new("/nowhere/scratch-home"));
        let none = Modifiers::new();
        set(
            &entry(&store, Service::Feed, &real, "k", &none).unwrap(),
            b"real",
        )
        .unwrap();
        let other = entry(&store, Service::Feed, &scratch, "k", &none).unwrap();
        assert_eq!(
            get(&other).unwrap(),
            None,
            "a scratch home read the real home's item"
        );
    }
}
