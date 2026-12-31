//! A test binary carries no keychain entitlement, so what is checked here of team sync's items is
//! the refusal. Storing and reading a seed needs the signed bundle: `examples/keychain_probe.rs`.
//! The login keychain the other items are in is one made for the test.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;

use brain_platform::dirs::Dirs;
use brain_platform::secret::{self, Service};
use security_framework::os::macos::keychain::SecKeychain;
use sha2::{Digest, Sha256};

/// Where a process whose `HOME` is `home` has its login keychain, which is then its default one.
fn login_keychain(home: &Path) -> PathBuf {
    home.join("Library/Keychains/login.keychain-db")
}

/// What `security` says, run with `home` as its home folder.
fn security(home: &Path, args: &[&str]) -> String {
    let out = Command::new("/usr/bin/security")
        .args(args)
        .env("HOME", home)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap()
}

/// The write that shows nothing found can be believed raises the unlock window of a locked login
/// keychain, which the person did not ask for.
#[test]
fn a_locked_login_keychain_is_refused_before_anything_is_written() {
    let home = tempfile::tempdir().unwrap();
    let keychain = login_keychain(home.path());
    std::fs::create_dir_all(keychain.parent().unwrap()).unwrap();
    // Made by its path, so no list and no default of anyone else's home changes.
    security(
        home.path(),
        &[
            "create-keychain",
            "-p",
            "throwaway",
            keychain.to_str().unwrap(),
        ],
    );

    let out = Command::new(std::env::current_exe().unwrap())
        .args([
            "secret_macos::asks_a_throwaway_login_keychain",
            "--exact",
            "--ignored",
        ])
        .env_remove("BRAIN_TEST_SECRETS")
        .env("HOME", home.path())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && said.contains("1 passed"),
        "{said}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
#[ignore = "run by a_locked_login_keychain_is_refused_before_anything_is_written"]
fn asks_a_throwaway_login_keychain() {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    // What follows writes to the default keychain and locks one: never any but this test's.
    let default = security(&home, &["default-keychain", "-d", "user"]);
    let own = home.file_name().unwrap().to_str().unwrap();
    assert!(
        home.starts_with(std::env::temp_dir()) && default.contains(own),
        "not a throwaway keychain: {default}"
    );
    // A write to a locked keychain then fails where it would have raised the window.
    let _quiet = SecKeychain::disable_user_interaction().unwrap();
    let dirs = Dirs::from_home(&home.join("brain"));
    let asks = |service| {
        [
            secret::load_in(service, &dirs, "none").map(|held| assert!(held.is_none())),
            secret::forget_in(service, &dirs, "none"),
        ]
    };
    let login = [Service::Sync, Service::Feed];

    for service in login {
        for answer in asks(service) {
            answer.unwrap_or_else(|e| panic!("{service:?} unlocked: {e}"));
        }
    }

    let keychain = login_keychain(&home);
    security(&home, &["lock-keychain", keychain.to_str().unwrap()]);
    for service in login {
        for answer in asks(service) {
            let err = answer.expect_err("a locked keychain was believed");
            assert_eq!(
                err.to_string(),
                "the login keychain is locked: unlock it, then try again",
                "{service:?}"
            );
            assert_eq!(err.kind(), ErrorKind::PermissionDenied, "{service:?}");
        }
    }
}

#[test]
fn an_unentitled_binary_is_refused_and_never_told_there_is_no_secret() {
    let home = tempfile::tempdir().unwrap();
    let dirs = Dirs::from_home(home.path());
    for refused in [
        secret::store_in(Service::Team, &dirs, "seed", b"not kept"),
        secret::load_in(Service::Team, &dirs, "seed").map(drop),
        secret::forget_in(Service::Team, &dirs, "seed"),
    ] {
        let err = refused.expect_err("an unsigned binary reached the keychain");
        assert!(
            err.to_string().starts_with("the Keychain refused: "),
            "{err}"
        );
        assert!(
            err.to_string().contains("entitlement"),
            "not the reason: {err}"
        );
    }
}

#[test]
fn the_machine_hash_is_this_machines_and_holds_still() {
    let hash = secret::machine_hash();
    assert_eq!(hash, secret::machine_hash());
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
