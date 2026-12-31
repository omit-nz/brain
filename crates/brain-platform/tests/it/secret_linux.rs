//! What is Linux's own. The tests of a real Secret Service use its default keyring, and one locks
//! it, so they are ignored, and CI's Linux job runs them in throwaway ones.

use std::collections::HashMap;
use std::io::Read;
use std::os::unix::net::UnixListener;
use std::process::Command;
use std::time::{Duration, Instant};

use brain_platform::dirs::Dirs;
use brain_platform::secret::{self, SERVICE, Service};
use secret_service::EncryptionType;
use secret_service::blocking::SecretService;
use sha2::{Digest, Sha256};

#[test]
fn the_machine_hash_is_this_machines_and_holds_still() {
    let hash = secret::machine_hash();
    assert_eq!(hash, secret::machine_hash());
    let id = std::fs::read_to_string("/etc/machine-id")
        .or_else(|_| std::fs::read_to_string("/var/lib/dbus/machine-id"))
        .unwrap();
    assert_eq!(hash, <[u8; 32]>::from(Sha256::digest(id.trim())));
}

/// A bus that takes the connection and never says a word, as a hung service is.
#[test]
fn a_secret_service_that_never_answers_is_given_up_on() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("bus");
    let _silent = UnixListener::bind(&socket).unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["secret_linux::asks_a_silent_bus", "--exact", "--ignored"])
        .env_remove("BRAIN_TEST_SECRETS")
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            format!("unix:path={}", socket.display()),
        )
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let begun = Instant::now();
    let done = loop {
        if let Some(done) = child.try_wait().unwrap() {
            break done;
        }
        if begun.elapsed() > Duration::from_secs(60) {
            child.kill().unwrap();
            panic!("the call never came back");
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let mut said = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut said)
        .unwrap();
    assert!(
        done.success() && said.contains("1 passed"),
        "{done}: {said}"
    );
}

#[test]
#[ignore = "run by a_secret_service_that_never_answers_is_given_up_on"]
fn asks_a_silent_bus() {
    let home = tempfile::tempdir().unwrap();
    let err = secret::load_in(Service::Team, &Dirs::from_home(home.path()), "seed").unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::TimedOut, "{err}");
}

#[test]
#[ignore = "locks the default keyring: CI's Linux job runs it in a throwaway one"]
fn a_secret_service_keeps_secrets_and_a_locked_one_is_refused() {
    assert_throwaway();
    crate::secret::round_trip();
    crate::secret::two_folders();
    crate::secret::two_services();
    crate::secret::released_keys_are_found();

    let home = tempfile::tempdir().unwrap();
    let dirs = Dirs::from_home(home.path());
    secret::store_in(Service::Team, &dirs, "seed", &[0xff, 0x00, 0x80]).unwrap();
    let service = SecretService::connect(EncryptionType::Plain).unwrap();
    let ours = service
        .search_items(HashMap::from([("service", SERVICE)]))
        .unwrap();
    assert_eq!(ours.unlocked.len(), 1);
    let raw = ours.unlocked[0].get_secret().unwrap();
    assert!(
        std::str::from_utf8(&raw).is_ok(),
        "KDE's wallet keeps only text: {raw:?}"
    );

    service.get_default_collection().unwrap().lock().unwrap();
    let answers = [
        (
            "store",
            secret::store_in(Service::Team, &dirs, "seed", b"newer"),
        ),
        (
            "load",
            secret::load_in(Service::Team, &dirs, "seed").map(drop),
        ),
        (
            "load of nothing",
            secret::load_in(Service::Team, &dirs, "none").map(drop),
        ),
        ("forget", secret::forget_in(Service::Team, &dirs, "seed")),
        (
            "load of a feed's key",
            secret::load_in(Service::Feed, &dirs, "seed").map(drop),
        ),
        (
            "forget of nothing",
            secret::forget_in(Service::Team, &dirs, "none"),
        ),
    ];
    for (call, answer) in answers {
        let err = answer.expect_err(call);
        assert!(
            err.to_string().contains("keyring is locked"),
            "{call}: {err}"
        );
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied, "{call}");
    }

    // The default keyring is now another, open one, and the item is in the locked one.
    let moved = Command::new("dbus-send")
        .args(["--session", "--print-reply"])
        .args(["--dest=org.freedesktop.secrets", "/org/freedesktop/secrets"])
        .args(["org.freedesktop.Secret.Service.SetAlias", "string:default"])
        .arg("objpath:/org/freedesktop/secrets/collection/session")
        .output()
        .unwrap();
    assert!(moved.status.success(), "{moved:?}");
    let err = secret::load_in(Service::Team, &dirs, "seed").expect_err("an item that is locked");
    assert!(err.to_string().contains("keyring is locked"), "{err}");
}

#[test]
#[ignore = "needs a Secret Service where no keyring was made: CI's Linux job runs it in one"]
fn a_secret_service_with_no_default_keyring_is_refused() {
    assert_throwaway();
    let home = tempfile::tempdir().unwrap();
    let dirs = Dirs::from_home(home.path());
    let answers = [
        (
            "store",
            secret::store_in(Service::Team, &dirs, "seed", b"not kept"),
        ),
        (
            "load",
            secret::load_in(Service::Team, &dirs, "seed").map(drop),
        ),
        ("forget", secret::forget_in(Service::Team, &dirs, "seed")),
    ];
    for (call, answer) in answers {
        let err = answer.expect_err(call);
        assert!(
            err.to_string().contains("no default keyring"),
            "{call}: {err}"
        );
        assert_eq!(err.kind(), std::io::ErrorKind::Unsupported, "{call}");
    }
}

/// These tests use the default keyring as their own and one locks it, so they run only where the
/// keyring is made for them. A new session bus does not move the keyring files: they are under the
/// home folder.
pub(crate) fn assert_throwaway() {
    assert_eq!(
        std::env::var("BRAIN_TEST_THROWAWAY_KEYRING").as_deref(),
        Ok("1"),
        "this test is for a throwaway keyring"
    );
    for home in ["HOME", "XDG_DATA_HOME"] {
        let held = std::env::var_os(home).map(std::path::PathBuf::from);
        assert!(
            held.is_some_and(|held| held.starts_with(std::env::temp_dir())),
            "{home} is not a temporary folder: this may be your own keyring"
        );
    }
}
