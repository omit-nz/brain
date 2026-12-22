//! The bytes these tests hold are frozen: they were built from the written layout and signed with
//! openssl, so a change to an encoding fails here.

mod body;
mod entry;
mod owners;
mod request;

use ed25519_dalek::SigningKey;

fn signer(n: u8) -> SigningKey {
    SigningKey::from_bytes(&[n; 32])
}
