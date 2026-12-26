//! The Zernio key `brain uninstall` takes out of the system's secret store.

use std::io::ErrorKind;

use anyhow::Context;
use brain_platform::dirs::Dirs;
use brain_platform::secret::Service;

use super::say;
use crate::config::Config;
use crate::zernio::{self, Key, Secrets, SystemSecrets};

pub(super) fn run(dirs: &Dirs, config: anyhow::Result<Option<Config>>) -> anyhow::Result<()> {
    let system = SystemSecrets(dirs);
    let faked = std::env::var("BRAIN_TEST_KEYCHAIN")
        .ok()
        .filter(|_| cfg!(debug_assertions))
        .map(|state| Faked(state == "locked"));
    let secrets: &dyn Secrets = match &faked {
        Some(faked) => faked,
        None => &system,
    };
    // Each brain's key has its own account, so the advice cannot be taken for another's.
    let item = format!(
        "the {} item with account {} in Keychain Access",
        Service::Feed.name(),
        zernio::account(dirs)
    );
    forget_key(config, secrets, &item)
}

/// Only `feed zernio connect` keeps a secret. It saves the accounts ticked, but a connect that
/// stopped part way can leave the key with none, so the key is always looked for.
pub(super) fn forget_key(
    config: anyhow::Result<Option<Config>>,
    secrets: &dyn Secrets,
    item: &str,
) -> anyhow::Result<()> {
    let connected = match config {
        Ok(config) => config.is_some_and(|c| !c.feed.zernio.accounts.is_empty()),
        // A config that cannot be read may have had an account.
        Err(_) => true,
    };
    let found = secrets.load();
    if matches!(found, Ok(None)) {
        return Ok(());
    }
    // A key that cannot be read may still be there, so it is forgotten all the same.
    match secrets.forget() {
        Ok(()) => say("Removed the Zernio key from your keychain."),
        // Nothing says there is a key, so a store that cannot be opened stops nothing.
        Err(_) if !connected && found.is_err() => say(&format!(
            "Could not open your keychain. If you connected Zernio, delete {item}."
        )),
        Err(e) => return Err(e).with_context(|| format!("the Zernio key; delete {item}")),
    }
    Ok(())
}

/// What a debug build given `BRAIN_TEST_KEYCHAIN` has in place of the login keychain, which no
/// test opens: an empty store, or with `locked` one that cannot be opened.
struct Faked(bool);

impl Faked {
    fn open(&self) -> std::io::Result<()> {
        if self.0 {
            return Err(ErrorKind::PermissionDenied.into());
        }
        Ok(())
    }
}

impl Secrets for Faked {
    fn store(&self, _: &Key) -> std::io::Result<()> {
        self.open()
    }
    fn load(&self) -> std::io::Result<Option<Key>> {
        self.open().map(|()| None)
    }
    fn forget(&self) -> std::io::Result<()> {
        self.open()
    }
}
