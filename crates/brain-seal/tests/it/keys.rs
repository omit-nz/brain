use brain_seal::testing;
use brain_seal::{
    DeviceSeed, EpochKey, Error, IdentityKey, IdentityPublic, IdentitySignature, WrapSecret,
    verify_identity,
};
use ed25519_dalek::SigningKey;
use sha2::{Digest, Sha256};
use zeroize::ZeroizeOnDrop;

use crate::support::{array, bytes_around_drop, hex, unhex, vector};

const DOMAIN: &[u8] = b"brain test v1";
const MESSAGE: &[u8] = b"a message to sign";

fn seed() -> DeviceSeed {
    DeviceSeed::from_bytes(&array("device_seed"))
}

fn org() -> [u8; 16] {
    array("org")
}

fn sha256(bytes: &[u8]) -> Vec<u8> {
    Sha256::digest(bytes).to_vec()
}

fn signed() -> (IdentityKey, IdentityPublic, IdentitySignature) {
    let key = seed().identity(org());
    let signature = key.sign(DOMAIN, MESSAGE);
    let public = key.public();
    (key, public, signature)
}

/// A second key, with its own signature, to take halves from.
fn other() -> (IdentityPublic, IdentitySignature) {
    let key = seed().identity([9; 16]);
    (key.public(), key.sign(DOMAIN, MESSAGE))
}

#[test]
fn a_seed_gives_the_same_identity_every_time() {
    assert_eq!(vector("domain"), DOMAIN);
    assert_eq!(vector("message"), MESSAGE);
    let public = seed().identity(org()).public();
    assert_eq!(public.ed25519, array::<32>("identity.ed25519"));
    assert_eq!(sha256(&*public.ml_dsa), vector("identity.ml_dsa.sha256"));
    assert_eq!(
        sha256(&public.to_bytes()),
        vector("identity.encoded.sha256")
    );
    let access = seed().access(org());
    assert_eq!(
        access.verifying_key().to_bytes(),
        array::<32>("relay.public")
    );
    assert_eq!(*seed().to_bytes(), array::<32>("device_seed"));
}

/// The one hash every other crate means by "the SHA-256 of an identity": the 1984 bytes of its
/// encoding and nothing else, so no request number or length goes into it.
#[test]
fn an_identity_hash_is_the_sha256_of_its_encoding_alone() {
    let public = seed().identity(org()).public();
    assert_eq!(public.hash().to_vec(), vector("identity.encoded.sha256"));
    assert_ne!(public.hash(), seed().identity([9; 16]).public().hash());
}

#[test]
fn two_organisations_share_no_public_key() {
    let (a, b) = (seed(), seed());
    let (one, two) = (a.identity(org()).public(), b.identity([9; 16]).public());
    assert_ne!(one.ed25519, two.ed25519);
    assert_ne!(one.ml_dsa, two.ml_dsa);
    assert_ne!(a.wrap_key(org()).1, b.wrap_key([9; 16]).1);
    let (access_one, access_two) = (a.access(org()), b.access([9; 16]));
    assert_ne!(access_one.verifying_key(), access_two.verifying_key());
    // The relay sees the access key, so it must not be the identity key.
    assert_ne!(one.ed25519, access_one.verifying_key().to_bytes());
    assert_ne!(DeviceSeed::random().identity(org()).public(), one);
    assert_ne!(
        *DeviceSeed::random().to_bytes(),
        *DeviceSeed::random().to_bytes()
    );
}

#[test]
fn an_identity_signature_has_one_encoding() {
    let (_, public, signature) = signed();
    let encoded = signature.to_bytes();
    assert_eq!(encoded.len(), 3374);
    assert_eq!(encoded[0], 1);
    assert_eq!(IdentitySignature::from_bytes(&encoded).unwrap(), signature);
    assert_eq!(public.to_bytes().len(), 1984);
    assert_eq!(
        IdentityPublic::from_bytes(&public.to_bytes()).unwrap(),
        public
    );

    let mut no_suite = encoded.clone();
    no_suite[0] = 0;
    assert_eq!(IdentitySignature::from_bytes(&no_suite), Err(Error::Suite));
    for bad in [
        &encoded[..3373],
        &encoded[..40],
        &encoded[..1],
        &[encoded.clone(), vec![0]].concat()[..],
        &[],
    ] {
        assert_eq!(IdentitySignature::from_bytes(bad), Err(Error::Malformed));
    }
    let long = [public.to_bytes(), vec![0]].concat();
    for bad in [&long[..], &public.to_bytes()[..1983], &[]] {
        assert_eq!(IdentityPublic::from_bytes(bad), Err(Error::Malformed));
    }
}

#[test]
fn a_signature_with_either_half_broken_is_refused() {
    let (_, public, signature) = signed();
    assert_eq!(
        verify_identity(&public, DOMAIN, MESSAGE, &signature),
        Ok(())
    );
    let check = |public: &IdentityPublic, signature: &IdentitySignature| {
        verify_identity(public, DOMAIN, MESSAGE, signature)
    };

    let mut ed = signature.clone();
    ed.ed25519[10] ^= 1;
    assert_eq!(check(&public, &ed), Err(Error::Signature));
    let mut ml = signature.clone();
    ml.ml_dsa[10] ^= 1;
    assert_eq!(check(&public, &ml), Err(Error::Signature));
    // Bytes that are no ML-DSA signature at all are refused, not read.
    let mut junk = signature.clone();
    *junk.ml_dsa = [0xff; 3309];
    assert_eq!(check(&public, &junk), Err(Error::Signature));
    let mut suite = signature.clone();
    suite.suite = 2;
    assert_eq!(check(&public, &suite), Err(Error::Suite));

    // The halves of two keys.
    let (other_public, other_signature) = other();
    for mixed in [
        IdentitySignature {
            ed25519: signature.ed25519,
            ml_dsa: other_signature.ml_dsa.clone(),
            suite: 1,
        },
        IdentitySignature {
            ed25519: other_signature.ed25519,
            ml_dsa: signature.ml_dsa.clone(),
            suite: 1,
        },
    ] {
        assert_eq!(check(&public, &mixed), Err(Error::Signature));
        assert_eq!(check(&other_public, &mixed), Err(Error::Signature));
    }
    let mixed_public = IdentityPublic {
        ed25519: public.ed25519,
        ml_dsa: other_public.ml_dsa.clone(),
    };
    assert_eq!(check(&mixed_public, &signature), Err(Error::Signature));

    // Another domain or message is another signature.
    let wrong = [
        verify_identity(&public, b"brain other v1", MESSAGE, &signature),
        verify_identity(&public, DOMAIN, b"another message", &signature),
    ];
    assert_eq!(wrong, [Err(Error::Signature); 2]);
}

#[test]
fn a_small_order_ed25519_key_signs_nothing() {
    // The identity point and S = 0 verify for every message unless a verifier is strict.
    let (public, signature) = other();
    let mut forged = signature.clone();
    forged.ed25519 = [0; 64];
    forged.ed25519[0] = 1;
    let mut small = public.clone();
    small.ed25519 = [0; 32];
    small.ed25519[0] = 1;
    assert_eq!(
        verify_identity(&small, DOMAIN, MESSAGE, &forged),
        Err(Error::Signature)
    );
}

/// NIST ACVP FIPS 204 sigVer, ML-DSA-65, one case marked passed. The file says where it is from.
#[test]
fn ml_dsa_65_matches_a_published_vector() {
    let case: serde_json::Value =
        serde_json::from_str(include_str!("vectors/acvp-ml-dsa-65.json")).unwrap();
    let field = |name: &str| unhex(case[name].as_str().unwrap());
    assert_eq!(case["testPassed"], true);
    let public: [u8; 1952] = field("pk").try_into().unwrap();
    let signature: [u8; 3309] = field("signature").try_into().unwrap();
    let (message, context) = (field("message"), field("context"));
    assert_eq!(
        testing::verify_ml_dsa(&public, &context, &message, &signature),
        Ok(())
    );

    let mut other = message.clone();
    other[0] ^= 1;
    for (context, message) in [(&context[..4], &message), (&context, &other)] {
        assert_eq!(
            testing::verify_ml_dsa(&public, context, message, &signature),
            Err(Error::Signature)
        );
    }
}

#[test]
fn an_identity_signature_built_elsewhere_verifies() {
    let signature = IdentitySignature::from_bytes(&vector("identity.signature")).unwrap();
    let public = seed().identity(org()).public();
    assert_eq!(
        verify_identity(&public, DOMAIN, MESSAGE, &signature),
        Ok(())
    );
    // Ed25519 signs the domain's length, the domain and the message, and signs the same every
    // time. The other half is hedged, so only a verifier can compare it.
    let ours = seed().identity(org()).sign(DOMAIN, MESSAGE);
    assert_eq!(ours.ed25519, signature.ed25519);
    assert_eq!(ours.suite, signature.suite);
}

#[test]
fn ml_dsa_signs_with_fresh_randomness() {
    let key = seed().identity(org());
    let (a, b) = (key.sign(DOMAIN, MESSAGE), key.sign(DOMAIN, MESSAGE));
    assert_eq!(a.ed25519, b.ed25519);
    assert_ne!(a.ml_dsa, b.ml_dsa);
    assert_eq!(verify_identity(&key.public(), DOMAIN, MESSAGE, &b), Ok(()));
}

#[test]
fn keys_zero_on_drop() {
    fn zeroed<T: ZeroizeOnDrop>() {}
    zeroed::<EpochKey>();
    zeroed::<DeviceSeed>();
    zeroed::<WrapSecret>();
    zeroed::<IdentityKey>();
    zeroed::<SigningKey>();
    // HKDF keeps its key as the state of its hash, so that must clear too.
    zeroed::<Sha256>();
}

/// The marker trait would hold with a field skipped or a drop left out of the way, so the bytes are
/// read back.
#[test]
fn a_key_is_zero_after_it_drops() {
    let (before, after) = bytes_around_drop(EpochKey::from_bytes(&[0xab; 32]));
    assert_eq!((before, after), (vec![0xab; 32], vec![0; 32]));
    let (before, after) = bytes_around_drop(DeviceSeed::from_bytes(&[0xcd; 32]));
    assert_eq!((before, after), (vec![0xcd; 32], vec![0; 32]));
}

/// The Ed25519 half is in the key itself, so it can be found there and watched go. The ML-DSA half
/// is on the heap, which cannot be read once it is freed: its zeroing is the crate's own `Drop`,
/// held by the marker trait above.
#[test]
fn an_identity_key_is_zero_after_it_drops() {
    let mut secret = [0u8; 32];
    hkdf::Hkdf::<Sha256>::new(Some(&org()), &array::<32>("device_seed"))
        .expand(b"brain/v1/identity/ed25519", &mut secret)
        .unwrap();
    let found = |bytes: &[u8]| bytes.windows(32).any(|w| w == secret);
    let (before, after) = bytes_around_drop(seed().identity(org()));
    assert!(found(&before), "the secret is not where it was looked for");
    assert!(!found(&after));
}

/// DESIGN.md says a thread that generates a key, signs or verifies has room on 1 MiB. Every other
/// test runs on a 2 MiB thread, which would hide a dependency that grew its stack.
#[test]
fn an_identity_works_on_a_one_mebibyte_stack() {
    std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(|| {
            let key = seed().identity(org());
            let signature = key.sign(DOMAIN, MESSAGE);
            assert_eq!(
                verify_identity(&key.public(), DOMAIN, MESSAGE, &signature),
                Ok(())
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn secrets_do_not_print() {
    let bytes: [u8; 32] = std::array::from_fn(|i| 200 + i as u8);
    let seed = DeviceSeed::from_bytes(&bytes);
    let epoch = EpochKey::from_bytes(&bytes);
    let shown = [
        format!("{seed:?}"),
        format!("{:?}", seed.identity(org())),
        format!("{epoch:?}"),
        format!("{:?}", seed.wrap_key(org()).0),
    ];
    let hidden = [
        "DeviceSeed(..)",
        "IdentityKey(..)",
        "EpochKey(..)",
        "WrapSecret(..)",
    ];
    assert_eq!(shown, hidden);
    for text in &shown {
        assert!(!text.contains(&hex(&bytes)) && !text.contains(&format!("{bytes:?}")));
    }
}
