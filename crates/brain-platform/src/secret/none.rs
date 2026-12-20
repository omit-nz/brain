//! A system brain keeps no secret store for: it refuses, and reads no machine id.

use std::collections::HashMap;
use std::sync::Arc;

use keyring_core::CredentialStore;

pub(super) const NO_STORE: &str = "brain keeps no secret store on this system, so team sync \
     cannot create or join a team here";

pub(super) const LABELS: bool = false;

pub(super) fn open() -> keyring_core::Result<Arc<CredentialStore>> {
    Err(keyring_core::Error::NotSupportedByStore(
        "no store on this system".into(),
    ))
}

pub(super) fn modifiers() -> HashMap<&'static str, &'static str> {
    HashMap::new()
}

pub(super) fn machine_id() -> Option<Vec<u8>> {
    None
}
