//! What is Windows's own. The Credential Manager's calls are in `secret` and in the store's tests.

use std::process::Command;

use brain_platform::secret;
use sha2::{Digest, Sha256};

#[test]
fn the_machine_hash_is_this_machines_and_holds_still() {
    let hash = secret::machine_hash();
    assert_eq!(hash, secret::machine_hash());
    let out = Command::new("reg")
        .args(["query", r"HKLM\SOFTWARE\Microsoft\Cryptography"])
        .args(["/v", "MachineGuid", "/reg:64"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    let guid = text.split_whitespace().last().unwrap();
    assert_eq!(hash, <[u8; 32]>::from(Sha256::digest(guid)));
}
