//! The data protection keychain, which answers only a binary signed with a keychain access group
//! and the provisioning profile that allows it: `Brain.app`'s. The login keychain has no access
//! policy, so nothing falls back to it.

use std::collections::HashMap;
use std::io;

use apple_native_keyring_store::protected::Store;
use keyring_core::api::CredentialStoreApi;
use keyring_core::{Entry, Error};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::SERVICE;

/// An account nothing is kept under: an account name of brain's own starts with a folder hash.
const NEVER_STORED: &str = "never-stored";

/// After first unlock, since the daemon syncs while the screen is locked, and on this device
/// only, so the item is in no backup restored elsewhere. The store is the unsynchronised one.
fn entry(account: &str) -> io::Result<Entry> {
    let policy = HashMap::from([("access-policy", "after-first-unlock-this-device-only")]);
    Store::new()
        .and_then(|store| store.build(SERVICE, account, Some(&policy)))
        .map_err(refused)
}

fn refused(e: Error) -> io::Error {
    io::Error::other(format!("the Keychain refused: {e}"))
}

pub(super) fn store(account: &str, secret: &[u8]) -> io::Result<()> {
    entry(account)?.set_secret(secret).map_err(refused)
}

pub(super) fn load(account: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    match entry(account)?.get_secret() {
        Ok(secret) => Ok(Some(Zeroizing::new(secret))),
        // A read that may not look also answers "no entry". A delete says it was refused.
        Err(Error::NoEntry) => forget(NEVER_STORED).map(|()| None),
        Err(e) => Err(refused(e)),
    }
}

pub(super) fn forget(account: &str) -> io::Result<()> {
    match entry(account)?.delete_credential() {
        Ok(()) | Err(Error::NoEntry) => Ok(()),
        Err(e) => Err(refused(e)),
    }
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
    Sha256::digest(id).into()
}
