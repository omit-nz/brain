//! The secret store. The tests that keep a secret use the owner-only file that backs the store in
//! a debug build with `BRAIN_TEST_SECRETS=1`, so they touch no person's real store; the refusal is
//! shown against the real store with no Secret Service to reach.

use std::io;

use brain_platform::dirs::Dirs;
use brain_platform::secret::{self, SERVICE, TEST_SECRETS};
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

/// The test store, for this process only: nextest runs each test in a process of its own.
fn test_store() {
    // SAFETY: nextest runs each test in its own process, and this runs before the test starts a
    // thread.
    unsafe { std::env::set_var(TEST_SECRETS, "1") };
}

fn home() -> (tempfile::TempDir, Dirs) {
    let root = tempfile::tempdir().unwrap();
    let dirs = Dirs::from_home(root.path());
    (root, dirs)
}

#[test]
fn a_secret_comes_back_and_is_forgotten() {
    test_store();
    let (_root, dirs) = home();
    assert!(secret::load(&dirs, "keys").unwrap().is_none());
    secret::store(&dirs, "keys", b"the seed").unwrap();
    assert_eq!(
        secret::load(&dirs, "keys")
            .unwrap()
            .as_deref()
            .map(Vec::as_slice),
        Some(&b"the seed"[..])
    );
    secret::store(&dirs, "keys", b"a new seed").unwrap();
    assert_eq!(
        secret::load(&dirs, "keys")
            .unwrap()
            .as_deref()
            .map(Vec::as_slice),
        Some(&b"a new seed"[..])
    );
    secret::forget(&dirs, "keys").unwrap();
    assert!(secret::load(&dirs, "keys").unwrap().is_none());
    // Forgetting what is not there is not an error: a wipe that stopped halfway runs again.
    secret::forget(&dirs, "keys").unwrap();
}

#[test]
fn two_names_are_two_items() {
    test_store();
    let (_root, dirs) = home();
    secret::store(&dirs, "keys", b"seed").unwrap();
    secret::store(&dirs, "ticket", b"ticket").unwrap();
    secret::forget(&dirs, "ticket").unwrap();
    assert!(secret::load(&dirs, "keys").unwrap().is_some());
    secret::forget(&dirs, "keys").unwrap();
}

/// A scratch `BRAIN_HOME` never reads the real seed: the item's account carries a hash of the
/// data folder, and the test store is one folder shared by every data folder, as the system's
/// store is.
#[test]
fn two_data_folders_never_share_a_secret() {
    test_store();
    let (_a, real) = home();
    let (_b, scratch) = home();
    secret::store(&real, "keys", b"real seed").unwrap();
    assert!(secret::load(&scratch, "keys").unwrap().is_none());
    secret::store(&scratch, "keys", b"scratch seed").unwrap();
    secret::forget(&scratch, "keys").unwrap();
    assert_eq!(
        secret::load(&real, "keys")
            .unwrap()
            .as_deref()
            .map(Vec::as_slice),
        Some(&b"real seed"[..])
    );
    secret::forget(&real, "keys").unwrap();
}

#[test]
fn a_name_that_is_not_one_plain_word_is_refused() {
    test_store();
    let (_root, dirs) = home();
    for name in ["", "../keys", "keys/x", "keys.x", "Keys", "k e y s"] {
        let err = secret::store(&dirs, name, b"seed").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "{name:?}");
    }
}

#[cfg(unix)]
#[test]
fn the_test_store_is_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    test_store();
    let (_root, dirs) = home();
    secret::store(&dirs, "keys", b"seed").unwrap();
    let dir = std::env::temp_dir().join("brain-test-secrets");
    assert_eq!(
        std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
        0o700
    );
    for file in std::fs::read_dir(&dir).unwrap() {
        let mode = file.unwrap().metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "a test secret readable by others");
    }
    secret::forget(&dirs, "keys").unwrap();
}

/// With no Secret Service to reach, Linux refuses, and says what is missing: nothing falls back
/// to a file. The bus address names a socket that does not exist, so a desktop running this
/// test does not reach its real store.
#[cfg(target_os = "linux")]
#[test]
fn with_no_secret_service_linux_refuses() {
    // SAFETY: as `test_store`.
    unsafe {
        std::env::remove_var(TEST_SECRETS);
        std::env::set_var(
            "DBUS_SESSION_BUS_ADDRESS",
            "unix:path=/nonexistent/brain-test-bus",
        );
    }
    let (_root, dirs) = home();
    for err in [
        secret::store(&dirs, "keys", b"seed").unwrap_err(),
        secret::load(&dirs, "keys").unwrap_err(),
        secret::forget(&dirs, "keys").unwrap_err(),
    ] {
        assert_eq!(err.kind(), io::ErrorKind::Unsupported);
        assert!(err.to_string().contains("Secret Service"), "{err}");
    }
}

#[test]
fn the_machine_hash_is_stable_and_names_a_machine() {
    let first = secret::machine_hash();
    assert_eq!(first, secret::machine_hash());
    assert_ne!(
        first,
        secret::machine_hash_of(None),
        "this machine's id was not read"
    );
    assert_ne!(
        secret::machine_hash_of(Some(b"one")),
        secret::machine_hash_of(Some(b"two"))
    );
}

/// The real Secret Service, by hand on a Linux desktop or under
/// `dbus-run-session -- sh -c 'echo -n x | gnome-keyring-daemon --unlock --components=secrets; ...'`:
/// an item comes back, two data folders are two items, and it is forgotten.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs a running, unlocked Secret Service"]
fn the_secret_service_keeps_a_secret() {
    // SAFETY: as `test_store`.
    unsafe { std::env::remove_var(TEST_SECRETS) };
    let (_a, dirs) = home();
    let (_b, other) = home();
    secret::store(&dirs, "keys", b"seed").unwrap();
    assert_eq!(
        secret::load(&dirs, "keys")
            .unwrap()
            .as_deref()
            .map(Vec::as_slice),
        Some(&b"seed"[..])
    );
    assert!(secret::load(&other, "keys").unwrap().is_none());
    secret::forget(&dirs, "keys").unwrap();
    assert!(secret::load(&dirs, "keys").unwrap().is_none());
}
