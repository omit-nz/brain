//! The Keychain. Team sync's items are in the data protection keychain, which answers only a binary
//! signed with a keychain access group and the provisioning profile that allows it: `Brain.app`'s.
//! The login keychain has no access policy, so nothing of team sync's falls back to it. The
//! `Sync` and `Feed` items are in the login keychain: a bare program may use it, and an item's
//! access list trusts the signed brain that wrote it, so a later release reads it with no window.

use std::collections::HashMap;
use std::io;

use apple_native_keyring_store::{keychain, protected};
use keyring_core::Entry;
use keyring_core::api::CredentialStoreApi;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::{Service, entry};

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
    entry::load_probed(account, |account| item(service, account))
}

pub(super) fn forget(service: Service, account: &str) -> io::Result<bool> {
    entry::forget_probed(account, |account| item(service, account))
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
    use super::hash_of_uuid;

    #[test]
    fn an_unset_hardware_id_is_no_hash() {
        assert_eq!(hash_of_uuid([0; 16]), None);
        assert!(hash_of_uuid([1; 16]).is_some());
    }
}
