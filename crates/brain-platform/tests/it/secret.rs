//! On macOS, one round trip through the real login keychain, which a store that needs a
//! provisioning profile could not make.

use brain_platform::dirs::Dirs;
use brain_platform::secret;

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
