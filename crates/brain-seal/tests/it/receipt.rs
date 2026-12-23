//! The receipt of a wipe against the bytes DESIGN.md writes.

use brain_seal::{
    Canonical, DeviceSeed, EpochKey, Error, IdentityKey, IdentitySignature, RECEIPT, Receipt,
    verify_identity,
};

use crate::control::assert_summary;
use crate::support::{array, vector};

fn fake() -> IdentitySignature {
    let mut bytes = vec![1];
    bytes.extend([0x81; 64]);
    bytes.extend([0x82; 3309]);
    IdentitySignature::from_bytes(&bytes).unwrap()
}

fn receipt(accepted_ms: Option<u64>) -> Receipt {
    Receipt {
        device: [0x51; 16],
        log: [0x33; 16],
        removal_seq: 9,
        accepted_ms,
        deleted: 3,
        left: 2,
        waiting: 1,
        at_ms: 123_456,
        signature: fake(),
    }
}

#[test]
fn a_receipt_has_the_encoding_design_writes() {
    assert_summary("receipt", &receipt(Some(1000)).to_bytes());
    assert_summary("receipt.unaccepted", &receipt(None).to_bytes());
    assert_eq!(RECEIPT, b"brain receipt v1");
}

#[test]
fn a_receipt_reads_back_and_refuses_what_is_not_one() {
    for accepted in [Some(1000), None] {
        let bytes = receipt(accepted).to_bytes();
        assert_eq!(Receipt::from_bytes(&bytes), Ok(receipt(accepted)));
        assert_eq!(
            Receipt::from_bytes(&bytes[..bytes.len() - 1]),
            Err(Error::Malformed)
        );
        assert_eq!(
            Receipt::from_bytes(&[bytes.as_slice(), &[0]].concat()),
            Err(Error::Malformed)
        );
    }
    let mut bad_tag = receipt(None).to_bytes();
    bad_tag[40] = 2;
    assert_eq!(Receipt::from_bytes(&bad_tag), Err(Error::Malformed));
}

fn key() -> IdentityKey {
    DeviceSeed::from_bytes(&array("device_seed")).identity([0x22; 16])
}

/// The receipt the independent program signed: accepted at 1000 ms, the signature it made.
fn signed_elsewhere() -> Receipt {
    Receipt {
        signature: IdentitySignature::from_bytes(&vector("receipt.signature")).unwrap(),
        ..receipt(Some(1000))
    }
}

#[test]
fn a_signed_receipt_has_the_encoding_design_writes() {
    let signed = signed_elsewhere();
    let bytes = signed.to_bytes();
    assert_summary("receipt.signed", &bytes);
    // What is signed is the encoding of every field but the signature.
    assert_eq!(bytes[..bytes.len() - 3374], vector("receipt.body"));
}

#[test]
fn a_signature_made_elsewhere_verifies_a_receipt() {
    assert_eq!(signed_elsewhere().verify(&key().public()), Ok(()));
}

#[test]
fn a_receipt_signed_here_signs_what_the_other_program_signed() {
    let signed = receipt(Some(1000)).sign(&key());
    // Ed25519 is deterministic; ML-DSA is hedged, so only the Ed25519 half is compared.
    assert_eq!(
        signed.signature.ed25519,
        signed_elsewhere().signature.ed25519
    );
    assert_eq!(signed.verify(&key().public()), Ok(()));
    assert_eq!(
        Receipt {
            signature: fake(),
            ..signed
        },
        receipt(Some(1000))
    );
}

#[test]
fn a_receipt_holds_only_for_every_field_it_signed() {
    let public = key().public();
    let signed = signed_elsewhere();
    let edits: [fn(&mut Receipt); 8] = [
        |r| r.device[0] ^= 1,
        |r| r.log[0] ^= 1,
        |r| r.removal_seq += 1,
        |r| r.accepted_ms = None,
        |r| r.deleted += 1,
        |r| r.left += 1,
        |r| r.waiting += 1,
        |r| r.at_ms += 1,
    ];
    for edit in edits {
        let mut moved = signed.clone();
        edit(&mut moved);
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
fn a_receipt_signature_belongs_to_its_domain() {
    let body = vector("receipt.body");
    let signature = signed_elsewhere().signature;
    assert_eq!(
        verify_identity(&key().public(), RECEIPT, &body, &signature),
        Ok(())
    );
    assert_eq!(
        verify_identity(&key().public(), b"brain op v1", &body, &signature),
        Err(Error::Signature)
    );
}

#[test]
fn a_sealed_receipt_opens_only_for_its_place_and_key() {
    let (org, log) = ([0x22; 16], [0x33; 16]);
    let key = EpochKey::random();
    let signed = receipt(Some(1000)).sign(&self::key());
    let sealed = signed.seal(org, 4, &key);
    assert_eq!(sealed.len(), 4 + 4096 + 73);
    assert_eq!(sealed[..4], 4u32.to_be_bytes());
    let given = |epoch| (epoch == 4).then_some(&key);
    assert_eq!(Receipt::open(org, log, &sealed, given), Ok(signed.clone()));

    let other = EpochKey::random();
    assert!(Receipt::open(org, log, &sealed, |_| Some(&other)).is_err());
    assert!(Receipt::open([0x23; 16], log, &sealed, given).is_err());
    assert!(Receipt::open(org, [0x34; 16], &sealed, given).is_err());
    let mut moved = sealed.clone();
    moved[..4].copy_from_slice(&5u32.to_be_bytes());
    assert!(Receipt::open(org, log, &moved, |_| Some(&key)).is_err());
    assert_eq!(
        Receipt::open(org, log, &sealed[..3], given),
        Err(Error::Malformed)
    );
}
