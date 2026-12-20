//! Windows: the Credential Manager, kept on this computer. Its store's default persistence,
//! `Enterprise`, roams with a domain profile to other computers; `Local` does not.

use std::collections::HashMap;
use std::sync::Arc;

use keyring_core::CredentialStore;
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6464KEY, RegGetValueW,
};

pub(super) const NO_STORE: &str = "the Windows Credential Manager cannot be reached to keep the \
     team sync key in, so team sync cannot create or join a team here";

/// The Credential Manager takes no label: its store refuses the modifier.
pub(super) const LABELS: bool = false;

pub(super) fn open() -> keyring_core::Result<Arc<CredentialStore>> {
    let store: Arc<CredentialStore> = windows_native_keyring_store::Store::new()?;
    Ok(store)
}

pub(super) fn modifiers() -> HashMap<&'static str, &'static str> {
    HashMap::from([("persistence", "Local")])
}

/// The `MachineGuid` Windows writes at setup, read from the 64 bit view of the registry whatever
/// this build's width.
pub(super) fn machine_id() -> Option<Vec<u8>> {
    let key = wide("SOFTWARE\\Microsoft\\Cryptography");
    let value = wide("MachineGuid");
    let mut buf = [0u16; 128];
    let mut len = u32::try_from(std::mem::size_of_val(&buf)).expect("a small buffer");
    // SAFETY: both names end in a NUL, and `len` is the size in bytes of `buf`, which outlives
    // the call.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut len,
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let chars = (len as usize / 2).min(buf.len());
    let id = String::from_utf16(&buf[..chars]).ok()?;
    let id = id.trim_end_matches('\0').trim();
    (!id.is_empty()).then(|| id.as_bytes().to_vec())
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
