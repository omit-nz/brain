//! The secret store's interface as the plan freezes it, and on macOS one round trip through the
//! real login keychain, which a store that needs a provisioning profile could not make.

use std::io;

use brain_platform::dirs::Dirs;
use brain_platform::secret::{self, SERVICE};
use zeroize::Zeroizing;

type Loaded = io::Result<Option<Zeroizing<Vec<u8>>>>;

#[test]
fn the_secret_store_keeps_its_four_signatures() {
    let _: fn(&Dirs, &str, &[u8]) -> io::Result<()> = secret::store;
    let _: fn(&Dirs, &str) -> Loaded = secret::load;
    let _: fn(&Dirs, &str) -> io::Result<()> = secret::forget;
    let _: fn() -> [u8; 32] = secret::machine_hash;
}

#[test]
fn every_secret_lives_under_one_service() {
    assert_eq!(SERVICE, "nz.omit.brain.sync");
}

/// The test binary is not signed with a provisioning profile, as brain is not: Apple's protected
/// store refuses both with -34018, the login keychain takes them.
#[cfg(target_os = "macos")]
#[test]
fn the_mac_keychain_keeps_and_forgets_a_feed_key() {
    use secret::Service;
    let home = tempfile::tempdir().unwrap();
    let dirs = Dirs::from_home(home.path());
    let name = "round-trip-test";
    secret::store_in(Service::Feed, &dirs, name, b"not a real key").unwrap();
    let back = secret::load_in(Service::Feed, &dirs, name).unwrap();
    secret::forget_in(Service::Feed, &dirs, name).unwrap();
    assert_eq!(
        back.as_deref().map(Vec::as_slice),
        Some(&b"not a real key"[..])
    );
    assert!(
        secret::load_in(Service::Feed, &dirs, name)
            .unwrap()
            .is_none()
    );
}
