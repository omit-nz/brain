//! The secret store's interface as the plan freezes it, and on macOS one round trip through the
//! real login keychain, which a store that needs a provisioning profile could not make.

use std::io;

use brain_platform::dirs::Dirs;
use brain_platform::secret::{self, SERVICE};
#[cfg(target_os = "macos")]
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

type Loaded = io::Result<Option<Zeroizing<Vec<u8>>>>;

#[test]
fn the_secret_store_keeps_its_four_signatures() {
    let _: fn(&Dirs, &str, &[u8]) -> io::Result<()> = secret::store;
    let _: fn(&Dirs, &str) -> Loaded = secret::load;
    let _: fn(&Dirs, &str) -> io::Result<()> = secret::forget;
    let _: fn() -> io::Result<[u8; 32]> = secret::machine_hash;
}

#[test]
fn sync_secrets_live_under_the_sync_service() {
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

    /// Takes the test's item out of the real login keychain however the test ends, a panic too.
    struct Forget<'a>(&'a Dirs, &'a str);
    impl Drop for Forget<'_> {
        fn drop(&mut self) {
            let _ = secret::forget_in(Service::Feed, self.0, self.1);
        }
    }

    let forget = Forget(&dirs, name);
    secret::store_in(Service::Feed, &dirs, name, b"not a real key").unwrap();
    let back = secret::load_in(Service::Feed, &dirs, name).unwrap();
    assert_eq!(
        back.as_deref().map(Vec::as_slice),
        Some(&b"not a real key"[..])
    );
    drop(forget);
    assert!(
        secret::load_in(Service::Feed, &dirs, name)
            .unwrap()
            .is_none()
    );
}

/// The hash is of this Mac's hardware id, as `ioreg` prints it.
#[cfg(target_os = "macos")]
#[test]
fn the_machine_hash_is_this_machines_and_holds_still() {
    let hash = secret::machine_hash().unwrap();
    assert_eq!(hash, secret::machine_hash().unwrap());
    let out = std::process::Command::new("/usr/sbin/ioreg")
        .args(["-rd1", "-c", "IOPlatformExpertDevice"])
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    let uuid = text
        .lines()
        .find(|l| l.contains("IOPlatformUUID"))
        .and_then(|l| l.split('"').nth(3))
        .unwrap();
    let raw: Vec<u8> = uuid
        .replace('-', "")
        .as_bytes()
        .chunks(2)
        .map(|b| u8::from_str_radix(std::str::from_utf8(b).unwrap(), 16).unwrap())
        .collect();
    assert_eq!(hash, <[u8; 32]>::from(Sha256::digest(raw)));
}
