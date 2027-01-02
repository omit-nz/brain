//! Team sync's keys, which `brain uninstall` takes out of the system's secret store. No release
//! has team sync yet, so this asks the store by name and needs none of it.

use anyhow::Context;
use brain_platform::dirs::Dirs;
use brain_platform::secret::{self, Service};

use super::say;

/// The items `brain_sync::Keys` keeps, the seed last, as `Keys::forget` has it.
const ITEMS: [&str; 2] = ["ticket", "keys"];

pub(super) fn forget(dirs: &Dirs) -> anyhow::Result<()> {
    let mut held = false;
    for item in ITEMS {
        match secret::forget_held(Service::Team, dirs, item) {
            Ok(was) => held |= was,
            // On a Mac these items answer only a signed app, and a build that is none was refused
            // when it would have kept one too. So a refusal counts only where a team was joined.
            Err(_) if !dirs.data.join(brain_index::files::SYNC).exists() => {}
            Err(e) => {
                return Err(e).with_context(|| {
                    format!(
                        "team sync's keys; delete the {} item with account {} in Keychain Access",
                        Service::Team.name(),
                        secret::account(Service::Team, dirs, item)
                    )
                });
            }
        }
    }
    if held {
        say("Removed team sync's keys from your keychain.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_item_team_sync_keeps_is_forgotten() {
        use brain_sync::keys::{KEYS_ITEM, TICKET_ITEM};
        assert_eq!(super::ITEMS, [TICKET_ITEM, KEYS_ITEM]);
    }
}
