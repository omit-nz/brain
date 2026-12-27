//! The three domains of joining, spelled as the plan spells them.

use brain_seal::codes::{JoinCode, JoinCodes, Number, RecoveryCode, commit};
use brain_seal::join::{
    Asked, CHALLENGE, Challenge, DONE, Reveal, SignedWelcome, WELCOME, Welcome, done_proof,
    verify_done,
};
use brain_seal::{
    Canonical, DeviceSeed, Error, IdentityKey, IdentitySignature, JoinSeed, WrapPublic,
    verify_identity,
};

use crate::codes::codes_of;
use crate::control::{assert_summary, device};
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

const ORG: [u8; 16] = [0x22; 16];
const LOG: [u8; 16] = [0x33; 16];

fn approver() -> Number {
    Number::for_request(&JoinSeed::from_bytes(&[0xa1; 32]), ORG, LOG, 4)
}

fn approver_reply() -> WrapPublic {
    JoinSeed::from_bytes(&[0xa1; 32]).reply_key(ORG).1
}

fn joiner_number() -> Number {
    Number::from_bytes(&[0x91; 32]).unwrap()
}

fn joiner_reply() -> WrapPublic {
    WrapPublic(Box::new([0x93; 1216]))
}

fn reveal() -> Reveal {
    Reveal {
        device: device(0x51, "laptop", 0x52, 0x54, 0x55),
        old_name: Some("Ada".into()),
        number: joiner_number(),
    }
}

fn asked() -> Asked {
    Asked {
        org: ORG,
        log: LOG,
        request: 4,
        commitment: commit(
            &reveal().device,
            &joiner_reply(),
            Some("Ada"),
            &joiner_number(),
        ),
        reply: joiner_reply(),
    }
}

/// The challenge the independent program signed.
fn challenge_elsewhere() -> Challenge {
    Challenge {
        inviter: key().public(),
        reply: approver_reply(),
        number: approver(),
        signature: IdentitySignature::from_bytes(&vector("challenge.signature")).unwrap(),
    }
}

#[test]
fn a_reveal_has_the_encoding_design_writes_and_reads_back() {
    let bytes = reveal().to_bytes();
    assert_summary("reveal", &bytes);
    assert_eq!(Reveal::from_bytes(&bytes), Ok(reveal()));
    assert_eq!(
        Reveal::from_bytes(&bytes[..bytes.len() - 1]),
        Err(Error::Malformed)
    );
    assert_eq!(
        Reveal::from_bytes(&[bytes.as_slice(), &[0]].concat()),
        Err(Error::Malformed)
    );
}

#[test]
fn a_challenge_has_the_encoding_design_writes_and_reads_back() {
    let bytes = challenge_elsewhere().to_bytes();
    assert_summary("challenge", &bytes);
    assert_eq!(Challenge::from_bytes(&bytes), Ok(challenge_elsewhere()));
    assert_eq!(
        Challenge::from_bytes(&bytes[..bytes.len() - 1]),
        Err(Error::Malformed)
    );
}

/// A buffer that grows leaves what was in it, the approver's number, in memory nobody clears.
#[test]
fn a_challenge_is_encoded_into_one_buffer_that_never_moves() {
    assert_eq!(challenge_elsewhere().to_bytes().capacity(), 8192);
}

#[test]
fn a_challenge_made_elsewhere_verifies_for_its_own_request() {
    let inviter = key().public().hash();
    assert_eq!(challenge_elsewhere().verify(&asked(), inviter), Ok(()));
}

#[test]
fn a_challenge_signed_here_signs_what_the_other_program_signed() {
    let there = challenge_elsewhere();
    let here = Challenge::sign(&asked(), there.reply.clone(), approver(), &key());
    assert_eq!(here.signature.ed25519, there.signature.ed25519);
    assert_eq!(here.verify(&asked(), key().public().hash()), Ok(()));
}

#[test]
fn a_challenge_holds_only_for_the_request_and_inviter_it_names() {
    let inviter = key().public().hash();
    let edits: [fn(&mut Asked); 5] = [
        |a| a.org[0] ^= 1,
        |a| a.log[0] ^= 1,
        |a| a.request += 1,
        |a| a.commitment[0] ^= 1,
        |a| a.reply.0[0] ^= 1,
    ];
    for edit in edits {
        let mut other = asked();
        edit(&mut other);
        assert_eq!(
            challenge_elsewhere().verify(&other, inviter),
            Err(Error::Signature)
        );
    }
    let mut moved = challenge_elsewhere();
    moved.reply.0[0] ^= 1;
    assert_eq!(moved.verify(&asked(), inviter), Err(Error::Signature));
    let mut moved = challenge_elsewhere();
    moved.number = joiner_number();
    assert_eq!(moved.verify(&asked(), inviter), Err(Error::Signature));
    let mut not_the_invite = inviter;
    not_the_invite[0] ^= 1;
    assert_eq!(
        challenge_elsewhere().verify(&asked(), not_the_invite),
        Err(Error::Signature)
    );
}

#[test]
fn another_inviter_that_signs_its_own_challenge_is_refused() {
    let stranger = DeviceSeed::from_bytes(&[9; 32]).identity(ORG);
    let there = challenge_elsewhere();
    let forged = Challenge::sign(&asked(), there.reply, approver(), &stranger);
    assert_eq!(
        forged.verify(&asked(), key().public().hash()),
        Err(Error::Signature)
    );
}

fn finish_code() -> brain_seal::codes::JoinCode {
    codes_of(
        ORG,
        &reveal().device,
        &joiner_reply(),
        &joiner_number(),
        &approver(),
    )
    .finish
}

fn done_elsewhere() -> IdentitySignature {
    IdentitySignature::from_bytes(&vector("done.signature")).unwrap()
}

#[test]
fn a_done_made_elsewhere_verifies() {
    assert_eq!(
        verify_done(
            &key().public(),
            ORG,
            LOG,
            4,
            &approver(),
            &finish_code(),
            &done_elsewhere()
        ),
        Ok(())
    );
    assert_eq!(
        verify_identity(&key().public(), DONE, &vector("done"), &done_elsewhere()),
        Ok(())
    );
}

#[test]
fn a_done_made_here_signs_what_the_other_program_signed() {
    let proof = done_proof(&key(), ORG, LOG, 4, &approver(), &finish_code());
    assert_eq!(proof.ed25519, done_elsewhere().ed25519);
}

#[test]
fn a_done_holds_only_for_every_part_it_signed() {
    let public = key().public();
    let proof = done_elsewhere();
    let approve = codes_of(
        ORG,
        &reveal().device,
        &joiner_reply(),
        &joiner_number(),
        &approver(),
    )
    .approve;
    for wrong in [
        verify_done(&public, ORG, ORG, 4, &approver(), &finish_code(), &proof),
        verify_done(
            &public,
            [0x23; 16],
            LOG,
            4,
            &approver(),
            &finish_code(),
            &proof,
        ),
        verify_done(&public, ORG, LOG, 5, &approver(), &finish_code(), &proof),
        verify_done(
            &public,
            ORG,
            LOG,
            4,
            &joiner_number(),
            &finish_code(),
            &proof,
        ),
        verify_done(&public, ORG, LOG, 4, &approver(), &approve, &proof),
    ] {
        assert_eq!(wrong, Err(Error::Signature));
    }
}

/// Compiles only while `$type` has none of `$bound`: with one, the call has two impls to choose.
macro_rules! assert_not {
    ($type:ty: $($bound:path),+) => {$({
        trait Ambiguous<A> {
            fn some_item() {}
        }
        impl<T: ?Sized> Ambiguous<()> for T {}
        struct Invalid;
        impl<T: ?Sized + $bound> Ambiguous<Invalid> for T {}
        let _ = <$type as Ambiguous<_>>::some_item;
    })+};
}

#[test]
fn join_secrets_do_not_print() {
    let number = Number::from_bytes(&[0x91; 32]).unwrap();
    assert_eq!(format!("{number:?}"), "Number(..)");
    let shown = format!("{:?}{:?}", reveal(), challenge_elsewhere());
    assert!(!shown.contains(&"145, ".repeat(3)), "the number is printed");
    assert!(shown.contains("Number(..)"));
    assert_not!(RecoveryCode: std::fmt::Debug, Clone);
    assert_not!(JoinCode: std::fmt::Debug, Clone);
    assert_not!(JoinCodes: std::fmt::Debug, Clone);
    assert_not!(JoinSeed: Clone);
}

#[test]
fn a_reveal_with_no_old_name_has_the_encoding_design_writes() {
    let unnamed = Reveal {
        old_name: None,
        ..reveal()
    };
    assert_summary("reveal.unnamed", &unnamed.to_bytes());
    assert_eq!(Reveal::from_bytes(&unnamed.to_bytes()), Ok(unnamed));
}

#[test]
fn a_reveal_with_a_name_the_team_would_not_hold_is_not_read() {
    let mut named = reveal();
    named.old_name = Some("Ada\u{202e}".into());
    assert_eq!(Reveal::from_bytes(&named.to_bytes()), Err(Error::Malformed));
    for computer in [
        "Laptop",
        "my laptop",
        "a--b",
        "-a",
        "a-",
        "",
        &"a".repeat(31),
    ] {
        let mut named = reveal();
        named.device.computer = computer.into();
        assert_eq!(
            Reveal::from_bytes(&named.to_bytes()),
            Err(Error::Malformed),
            "{computer}"
        );
    }
}

#[test]
fn a_reveal_gives_its_codes_only_for_its_own_commitment_and_key() {
    let opener = reveal().device.access;
    let codes = reveal().check(&asked(), &opener, &approver()).unwrap();
    assert_eq!(codes.finish.text(), finish_code().text());

    let mut ground = reveal();
    ground.number = Number::from_bytes(&[0x92; 32]).unwrap();
    assert_eq!(
        ground.check(&asked(), &opener, &approver()).err(),
        Some(Error::Commitment)
    );
    let mut renamed = reveal();
    renamed.old_name = None;
    assert_eq!(
        renamed.check(&asked(), &opener, &approver()).err(),
        Some(Error::Commitment)
    );
    let mut other = opener;
    other[0] ^= 1;
    assert_eq!(
        reveal().check(&asked(), &other, &approver()).err(),
        Some(Error::Signature)
    );
}
