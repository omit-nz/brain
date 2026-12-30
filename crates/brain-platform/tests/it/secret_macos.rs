//! A test binary carries no keychain entitlement, so what is checked here is the refusal. Storing
//! and reading a seed needs the signed bundle: `examples/keychain_probe.rs`.

use brain_platform::dirs::Dirs;
use brain_platform::secret::{self, Service};
use sha2::{Digest, Sha256};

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
