//! Linux: the Secret Service (GNOME Keyring, KWallet and others) over the session bus. With no
//! Secret Service to reach, as on a server with no desktop, brain refuses; a session there needs
//! one started for it.

use std::collections::HashMap;
use std::sync::Arc;

use keyring_core::CredentialStore;

pub(super) const NO_STORE: &str = "this computer has no Secret Service to keep the team sync key \
     in (GNOME Keyring, KWallet or another, reached over the session bus), so team sync cannot \
     create or join a team here";

/// The Secret Service shows each item's label in its own window.
pub(super) const LABELS: bool = true;

pub(super) fn open() -> keyring_core::Result<Arc<CredentialStore>> {
    let store: Arc<CredentialStore> = zbus_secret_service_keyring_store::Store::new()?;
    Ok(store)
}

/// The default collection, whose lock the desktop opens at login.
pub(super) fn modifiers() -> HashMap<&'static str, &'static str> {
    HashMap::new()
}

/// systemd's machine id, or D-Bus's where systemd keeps none.
pub(super) fn machine_id() -> Option<Vec<u8>> {
    ["/etc/machine-id", "/var/lib/dbus/machine-id"]
        .iter()
        .find_map(|path| {
            let id = std::fs::read(path).ok()?;
            let id = id.trim_ascii();
            (!id.is_empty()).then(|| id.to_vec())
        })
}
