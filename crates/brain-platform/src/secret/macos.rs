//! macOS: the seam the Keychain store fills. That store is its own piece of work, done on a Mac
//! against the signed `Brain.app` (the plan's Task 9, Steps 3b and 3c): until it lands, macOS
//! refuses as a computer with no store does, and nothing falls back to a file.
//!
//! What fills it, from the plan: `apple_native_keyring_store::protected::Store` built with
//! `cloud-sync` `false`, so the item never reaches iCloud Keychain, and the modifier
//! `access-policy` `after-first-unlock-this-device-only`, because the daemon syncs while the
//! screen is locked. `LABELS` stays false: that store takes no label.

use std::collections::HashMap;
use std::sync::Arc;

use keyring_core::CredentialStore;

pub(super) const NO_STORE: &str = "the macOS Keychain store for the team sync key is not built \
     yet, so team sync cannot create or join a team on this Mac";

pub(super) const LABELS: bool = false;

pub(super) fn open() -> keyring_core::Result<Arc<CredentialStore>> {
    Err(keyring_core::Error::NotSupportedByStore(
        "the Keychain store comes with its own change".into(),
    ))
}

pub(super) fn modifiers() -> HashMap<&'static str, &'static str> {
    HashMap::from([("access-policy", "after-first-unlock-this-device-only")])
}

/// The hardware's `IOPlatformUUID`, as `ioreg` prints it.
pub(super) fn machine_id() -> Option<Vec<u8>> {
    let out = std::process::Command::new("/usr/sbin/ioreg")
        .args(["-rd1", "-c", "IOPlatformExpertDevice"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?;
    let line = text.lines().find(|l| l.contains("\"IOPlatformUUID\""))?;
    let id = line.split('"').nth(3)?.trim();
    (!id.is_empty()).then(|| id.as_bytes().to_vec())
}
