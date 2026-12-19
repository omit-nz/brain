//! The Credential Manager. A credential is this computer's alone (`Local`): the store crate's
//! default, `Enterprise`, roams with a domain profile.

use std::collections::HashMap;
use std::io;
use std::sync::{Mutex, PoisonError};

use keyring_core::Entry;
use keyring_core::api::CredentialStoreApi;
use windows_native_keyring_store::Store;
use windows_sys::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6464KEY, RegGetValueW,
};
use zeroize::Zeroizing;

use super::{SERVICE, entry, hash_of_id};

/// An account no secret is kept under: an account name of brain's own starts with a folder hash.
const NEVER_STORED: &str = "never-stored";

fn item(account: &str) -> io::Result<Entry> {
    let local = HashMap::from([("persistence", "Local")]);
    Store::new()
        .and_then(|store| store.build(SERVICE, account, Some(&local)))
        .map_err(entry::refused)
}

pub(super) fn store(account: &str, secret: &[u8]) -> io::Result<()> {
    entry::store(&item(account)?, secret)
}

pub(super) fn load(account: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    entry::load(&item(account)?, reachable)
}

pub(super) fn forget(account: &str) -> io::Result<()> {
    entry::forget(&item(account)?, reachable)
}

/// A logon with no credential set, as a network logon, is documented to be refused on a read and
/// a delete as on a write. brain does not rest on that, since a Mac's keychain answers those "no
/// entry": nothing is taken to be missing until a write is accepted.
fn reachable() -> io::Result<()> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _held = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    entry::takes_a_write(&item(&probe())?)
}

/// Each process has its own, so one never deletes another's between its write and its delete.
fn probe() -> String {
    format!("{NEVER_STORED}/{}", std::process::id())
}

pub(super) fn machine_hash() -> [u8; 32] {
    hash_of_id([machine_guid()]).expect("this computer gave no machine id")
}

/// The id Windows writes when it is installed.
fn machine_guid() -> io::Result<String> {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let key = wide(r"SOFTWARE\Microsoft\Cryptography");
    let value = wide("MachineGuid");
    let mut guid = [0u16; 64];
    let mut bytes = size_of_val(&guid) as u32;
    // SAFETY: both names end in a nul, `guid` is `bytes` long, and all outlive the call.
    let code = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY,
            std::ptr::null_mut(),
            guid.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if code != 0 {
        return Err(io::Error::from_raw_os_error(code as i32));
    }
    // The string is returned with its nul, which `bytes` counts.
    Ok(String::from_utf16_lossy(
        &guid[..(bytes as usize / 2).saturating_sub(1)],
    ))
}

#[cfg(test)]
mod tests {
    use super::{NEVER_STORED, forget, item, load, probe, store};

    #[test]
    fn a_credential_stays_on_this_computer() {
        let account = format!("{NEVER_STORED}/local-{}", std::process::id());
        store(&account, b"a made-up secret").unwrap();
        let held = item(&account).unwrap().get_attributes();
        forget(&account).unwrap();
        assert_eq!(held.unwrap()["persistence"], "Local");
    }

    /// Something left where the probe writes is gone once the probe has run.
    #[test]
    fn nothing_is_taken_to_be_missing_before_a_write_is_accepted() {
        let absent = format!("{NEVER_STORED}/absent-{}", std::process::id());
        for call in [|a: &str| load(a).map(drop), forget] {
            store(&probe(), b"left here").unwrap();
            call(&absent).unwrap();
            assert!(load(&probe()).unwrap().is_none(), "no write was asked");
        }
    }
}
