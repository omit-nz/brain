//! The Credential Manager. A credential is this computer's alone (`Local`): the store crate's
//! default, `Enterprise`, roams with a domain profile.

use std::collections::HashMap;
use std::io;

use keyring_core::Entry;
use keyring_core::api::CredentialStoreApi;
use windows_native_keyring_store::Store;
use windows_sys::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6464KEY, RegGetValueW,
};
use zeroize::Zeroizing;

use super::{Service, entry, hash_of_id};

fn item(service: Service, account: &str) -> io::Result<Entry> {
    let local = HashMap::from([("persistence", "Local")]);
    Store::new()
        .and_then(|store| store.build(service.name(), account, Some(&local)))
        .map_err(entry::refused)
}

pub(super) fn store(service: Service, account: &str, secret: &[u8]) -> io::Result<()> {
    entry::store(&item(service, account)?, secret)
}

pub(super) fn load(service: Service, account: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    entry::load_probed(account, || Ok(()), |account| item(service, account))
}

pub(super) fn forget(service: Service, account: &str) -> io::Result<()> {
    entry::forget_probed(account, || Ok(()), |account| item(service, account))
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
    // `bytes` counts the string's nul, which `hash_of_id` takes off.
    Ok(String::from_utf16_lossy(&guid[..bytes as usize / 2]))
}

#[cfg(test)]
mod tests {
    use super::super::Service;
    use super::super::entry::probe_account;
    use super::{forget, item, load, store};

    #[test]
    fn a_credential_stays_on_this_computer() {
        let account = format!("never-stored/local-{}", std::process::id());
        for service in [Service::Team, Service::Sync, Service::Feed] {
            store(service, &account, b"a made-up secret").unwrap();
            let held = item(service, &account).unwrap().get_attributes();
            forget(service, &account).unwrap();
            assert_eq!(held.unwrap()["persistence"], "Local");
        }
    }

    /// Something left where the probe writes is gone once the probe has run.
    #[test]
    fn nothing_is_taken_to_be_missing_before_a_write_is_accepted() {
        let absent = format!("never-stored/absent-{}", std::process::id());
        let probe = probe_account();
        /// Takes what was left there out however the test ends.
        struct Forget<'a>(&'a str);
        impl Drop for Forget<'_> {
            fn drop(&mut self) {
                let _ = forget(Service::Team, self.0);
            }
        }
        let _left = Forget(&probe);
        for call in [
            |a: &str| load(Service::Team, a).map(drop),
            |a: &str| forget(Service::Team, a),
        ] {
            store(Service::Team, &probe, b"left here").unwrap();
            call(&absent).unwrap();
            assert!(
                load(Service::Team, &probe).unwrap().is_none(),
                "no write was asked"
            );
        }
    }
}
