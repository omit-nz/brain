//! The Keychain. Team sync's items are in the data protection keychain, which answers only a binary
//! signed with a keychain access group and the provisioning profile that allows it: `Brain.app`'s.
//! The login keychain has no access policy, so nothing of team sync's falls back to it. The
//! `Sync` and `Feed` items are in the login keychain: a bare program may use it, and an item's
//! access list trusts the signed brain that wrote it, so a later release reads it with no window.
//! A load or forget that finds no such item while the login keychain is locked is refused, and
//! writes nothing.

use std::collections::HashMap;
use std::io;

use apple_native_keyring_store::{keychain, protected};
use core_foundation::base::{CFTypeRef, OSStatus, TCFType};
use keyring_core::Entry;
use keyring_core::api::CredentialStoreApi;
use security_framework::base::Error;
use security_framework::os::macos::keychain::{SecKeychain, SecPreferencesDomain};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::{Service, entry};

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    /// Writes what `keychain` allows now into `status`. It raises no window, locked or not.
    fn SecKeychainGetStatus(keychain: CFTypeRef, status: *mut u32) -> OSStatus;
}

/// `kSecUnlockStateStatus`.
const UNLOCKED: u32 = 1;

/// Team sync's items are read after first unlock, since the daemon syncs while the screen is
/// locked, and on this device only, so none is in a backup restored elsewhere. The store is the
/// unsynchronised one.
fn item(service: Service, account: &str) -> io::Result<Entry> {
    match service {
        Service::Team => {
            let policy = HashMap::from([("access-policy", "after-first-unlock-this-device-only")]);
            protected::Store::new()
                .and_then(|store| store.build(service.name(), account, Some(&policy)))
        }
        Service::Sync | Service::Feed => {
            keychain::Store::new().and_then(|store| store.build(service.name(), account, None))
        }
    }
    .map_err(entry::refused)
}

pub(super) fn store(service: Service, account: &str, secret: &[u8]) -> io::Result<()> {
    entry::store(&item(service, account)?, secret)
}

pub(super) fn load(service: Service, account: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    let may_write = || may_write(service, login_keychain);
    entry::load_probed(account, may_write, |account| item(service, account))
}

pub(super) fn forget(service: Service, account: &str) -> io::Result<()> {
    let may_write = || may_write(service, login_keychain);
    entry::forget_probed(account, may_write, |account| item(service, account))
}

/// The keychain the store of `Sync` and `Feed` items writes to.
fn login_keychain() -> Result<SecKeychain, Error> {
    SecKeychain::default_for_domain(SecPreferencesDomain::User)
}

/// Asked where nothing is found, before the write that shows whether that can be believed. A write
/// to a locked keychain raises its unlock window, so there it is refused instead. Team sync's items
/// are in another keychain, which this says nothing about.
fn may_write(
    service: Service,
    login: impl FnOnce() -> Result<SecKeychain, Error>,
) -> io::Result<()> {
    if service == Service::Team {
        return Ok(());
    }
    let refused = |e| entry::refused(keychain::decode_error(e));
    let login = login().map_err(refused)?;
    let mut status = 0;
    // SAFETY: `login` holds its keychain over the call, and `status` is the one word written.
    let code = unsafe { SecKeychainGetStatus(login.as_CFTypeRef(), &mut status) };
    if code != 0 {
        return Err(refused(Error::from_code(code)));
    }
    if status & UNLOCKED == 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the login keychain is locked: unlock it, then try again",
        ));
    }
    Ok(())
}

pub(super) fn machine_hash() -> [u8; 32] {
    let mut id = [0u8; 16];
    let wait = libc::timespec {
        tv_sec: 5,
        tv_nsec: 0,
    };
    // SAFETY: `id` is the 16 bytes `gethostuuid` writes, and `wait` outlives the call.
    let code = unsafe { libc::gethostuuid(id.as_mut_ptr(), &wait) };
    assert_eq!(code, 0, "this Mac gave no hardware id");
    hash_of_uuid(id).expect("this Mac gave no hardware id")
}

/// All zeros is an id nothing has set, as on Linux and Windows.
fn hash_of_uuid(id: [u8; 16]) -> Option<[u8; 32]> {
    (id != [0; 16]).then(|| Sha256::digest(id).into())
}

#[cfg(test)]
mod tests {
    use security_framework::base::Error;
    use security_framework::os::macos::keychain::SecKeychain;

    use super::{Service, hash_of_uuid, may_write};

    /// `errSecNoDefaultKeychain`.
    const NO_DEFAULT: i32 = -25307;

    #[test]
    fn team_syncs_items_are_not_asked_about_the_login_keychain() {
        let lost = || Err(Error::from_code(NO_DEFAULT));
        may_write(Service::Team, lost).unwrap();
        for service in [Service::Sync, Service::Feed] {
            assert!(may_write(service, lost).is_err(), "{service:?}");
        }
    }

    #[test]
    fn a_keychain_that_cannot_be_asked_is_refused_as_the_keychain_says() {
        let dir = tempfile::tempdir().unwrap();
        let none = || SecKeychain::open(dir.path().join("none.keychain-db"));
        let err = may_write(Service::Feed, none).unwrap_err();
        assert!(
            err.to_string().starts_with("the Keychain refused: "),
            "{err}"
        );
    }

    #[test]
    fn an_unset_hardware_id_is_no_hash() {
        assert_eq!(hash_of_uuid([0; 16]), None);
        assert!(hash_of_uuid([1; 16]).is_some());
    }
}
