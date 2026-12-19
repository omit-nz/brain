//! The three domains of joining, spelled as the plan spells them.

use brain_seal::join::{CHALLENGE, DONE, SignedWelcome, WELCOME, Welcome};
use brain_seal::{Canonical, DeviceSeed, Error, IdentityKey, IdentitySignature, verify_identity};

use crate::control::assert_summary;
use crate::support::{array, vector};

#[test]
fn every_join_message_has_its_own_domain() {
    assert_eq!(CHALLENGE, b"brain challenge v1");
    assert_eq!(WELCOME, b"brain welcome v1");
    assert_eq!(DONE, b"brain done v1");
}

fn key() -> IdentityKey {
    DeviceSeed::from_bytes(&array("device_seed")).identity([0x22; 16])
}

fn welcome() -> Welcome {
    Welcome {
        team_seq: 12,
        team_hash: [0x61; 32],
        joiner: [0x71; 32],
        request: 4,
    }
}

/// The welcome the independent program signed, and the signature it made.
fn signed_elsewhere() -> SignedWelcome {
    SignedWelcome {
        welcome: welcome(),
        signature: IdentitySignature::from_bytes(&vector("welcome.signature")).unwrap(),
    }
}

#[test]
fn a_welcome_has_the_encoding_design_writes() {
    assert_eq!(welcome().to_bytes(), vector("welcome"));
    assert_eq!(Welcome::from_bytes(&vector("welcome")), Ok(welcome()));
    assert_summary("signed_welcome", &signed_elsewhere().to_bytes());
}

#[test]
fn a_welcome_reads_back_and_refuses_what_is_not_one() {
    let bytes = signed_elsewhere().to_bytes();
    assert_eq!(SignedWelcome::from_bytes(&bytes), Ok(signed_elsewhere()));
    assert_eq!(
        SignedWelcome::from_bytes(&bytes[..bytes.len() - 1]),
        Err(Error::Malformed)
    );
    assert_eq!(
        SignedWelcome::from_bytes(&[bytes.as_slice(), &[0]].concat()),
        Err(Error::Malformed)
    );
    assert_eq!(
        Welcome::from_bytes(&vector("welcome")[..79]),
        Err(Error::Malformed)
    );
}

#[test]
fn a_signature_made_elsewhere_verifies_a_welcome() {
    assert_eq!(signed_elsewhere().verify(&key().public()), Ok(()));
}

#[test]
fn a_welcome_signed_here_signs_what_the_other_program_signed() {
    let signed = SignedWelcome::sign(welcome(), &key());
    // Ed25519 is deterministic; ML-DSA is hedged, so only the Ed25519 half is compared.
    assert_eq!(
        signed.signature.ed25519,
        signed_elsewhere().signature.ed25519
    );
    assert_eq!(signed.verify(&key().public()), Ok(()));
}

#[test]
fn a_welcome_holds_only_for_every_field_it_signed() {
    let public = key().public();
    let signed = signed_elsewhere();
    let edits: [fn(&mut Welcome); 4] = [
        |w| w.team_seq += 1,
        |w| w.team_hash[0] ^= 1,
        |w| w.joiner[0] ^= 1,
        |w| w.request += 1,
    ];
    for edit in edits {
        let mut moved = signed.clone();
        edit(&mut moved.welcome);
        assert_eq!(moved.verify(&public), Err(Error::Signature));
    }
    let mut other = signed.clone();
    other.signature.ml_dsa[0] ^= 1;
    assert_eq!(other.verify(&public), Err(Error::Signature));
    let mut other = signed.clone();
    other.signature.ed25519[0] ^= 1;
    assert_eq!(other.verify(&public), Err(Error::Signature));
    let stranger = DeviceSeed::from_bytes(&[9; 32])
        .identity([0x22; 16])
        .public();
    assert_eq!(signed.verify(&stranger), Err(Error::Signature));
}

#[test]
fn a_welcome_signature_belongs_to_its_domain() {
    let message = vector("welcome");
    let signature = signed_elsewhere().signature;
    assert_eq!(
        verify_identity(&key().public(), WELCOME, &message, &signature),
        Ok(())
    );
    assert_eq!(
        verify_identity(&key().public(), CHALLENGE, &message, &signature),
        Err(Error::Signature)
    );
}
