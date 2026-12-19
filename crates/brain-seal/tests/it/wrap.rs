use brain_seal::testing;
use brain_seal::{
    DeviceSeed, EpochKey, Error, FileCtx, WrapCtx, WrapKind, WrapPublic, WrapSecret, open_file,
    seal_file, unwrap, wrap,
};
use hpke::aead::ChaCha20Poly1305;
use hpke::kdf::HkdfSha256;
use hpke::kem::XWingRejectNonContrib;
use hpke::{Deserializable, OpModeS, Serializable, single_shot_seal};
use sha2::{Digest, Sha256};

use crate::support::{array, bytes_around_drop, small_order_points, unhex, vector};

fn ctx() -> WrapCtx {
    WrapCtx {
        kind: WrapKind::LogKey,
        org: [2; 16],
        log: [3; 16],
        epoch: 7,
    }
}

fn device(n: u8) -> (WrapSecret, WrapPublic) {
    DeviceSeed::from_bytes(&[n; 32]).wrap_key([2; 16])
}

fn file_ctx() -> FileCtx {
    FileCtx {
        org: [2; 16],
        log: [3; 16],
        epoch: 7,
        file_id: [4; 16],
    }
}

/// A wrap of a 32 byte key, for the device with this number.
fn wrapped(n: u8) -> Vec<u8> {
    wrap(&device(n).1, &ctx(), &[5; 32]).unwrap()
}

#[test]
fn a_wrap_opens_only_for_its_device_and_context() {
    let (secret, public) = device(1);
    let sealed = wrap(&public, &ctx(), &[5; 32]).unwrap();
    assert_eq!(*unwrap(&secret, &ctx(), &sealed).unwrap(), [5; 32]);

    assert_eq!(unwrap(&device(2).0, &ctx(), &sealed), Err(Error::Open));
    let elsewhere = [
        WrapCtx {
            kind: WrapKind::Challenge,
            ..ctx()
        },
        WrapCtx {
            kind: WrapKind::Reveal,
            ..ctx()
        },
        WrapCtx {
            kind: WrapKind::Welcome,
            ..ctx()
        },
        WrapCtx {
            org: [9; 16],
            ..ctx()
        },
        WrapCtx {
            log: [9; 16],
            ..ctx()
        },
        WrapCtx { epoch: 8, ..ctx() },
    ];
    for other in elsewhere {
        assert_eq!(unwrap(&secret, &other, &sealed), Err(Error::Open));
    }
    // Every 61st byte, and each end of the parts.
    let ends = [0, 1, 1120, 1121, 1136, 1168];
    for at in (0..sealed.len()).step_by(61).chain(ends) {
        let mut flipped = sealed.clone();
        flipped[at] ^= 1;
        assert!(unwrap(&secret, &ctx(), &flipped).is_err(), "byte {at}");
    }
    for cut in [0, 1, 1120, 1121, 1136, 1168] {
        assert!(
            unwrap(&secret, &ctx(), &sealed[..cut]).is_err(),
            "{cut} bytes"
        );
    }
}

#[test]
fn a_wrapped_key_is_1169_bytes() {
    assert_eq!(wrapped(1).len(), 1 + 1120 + 32 + 16);
    assert_ne!(wrapped(1), wrapped(1), "a wrap is fresh every time");
}

#[test]
fn an_unknown_wrap_suite_is_refused() {
    let sealed = wrapped(1);
    for suite in [0, 2] {
        let mut other = sealed.clone();
        other[0] = suite;
        assert_eq!(unwrap(&device(1).0, &ctx(), &other), Err(Error::Suite));
    }
}

#[test]
fn a_wrap_whose_x25519_part_is_a_low_order_point_is_refused() {
    let sealed = wrapped(1);
    // The last 32 bytes of the encapsulated key are the X25519 point. Every point of small order
    // gives a shared secret of all zeros, however it is spelled.
    let points = small_order_points();
    assert_eq!(points.len(), 14);
    for point in points {
        let mut low = sealed.clone();
        low[1089..1121].copy_from_slice(&point);
        // Only the rejecting variant fails here, and at decapsulation. Plain X-Wing decapsulates
        // and then fails to open, which is another error.
        assert_eq!(
            unwrap(&device(1).0, &ctx(), &low),
            Err(Error::Decapsulation),
            "{point:?}"
        );
    }
}

#[test]
fn a_wrap_to_a_low_order_x25519_half_is_refused() {
    let (secret, public) = device(1);
    // The last 32 bytes of a public key are its X25519 half. A wrap to any small-order point opens
    // for no one, so the writer is told at once and not left with a wrap nobody can read.
    for point in small_order_points() {
        let mut low = public.clone();
        low.0[1184..].copy_from_slice(&point);
        assert_eq!(
            wrap(&low, &ctx(), &[5; 32]),
            Err(Error::Malformed),
            "{point:?}"
        );
    }
    // The next point over is no problem, and the real key still opens its wrap.
    let mut near = public.clone();
    near.0[1184..].copy_from_slice(&[0x09; 32]);
    assert!(wrap(&near, &ctx(), &[5; 32]).is_ok());
    let sealed = wrap(&public, &ctx(), &[5; 32]).unwrap();
    assert_eq!(*unwrap(&secret, &ctx(), &sealed).unwrap(), [5; 32]);
}

#[test]
fn an_epoch_key_travels_in_a_wrap() {
    let (secret, public) = device(1);
    let (k, file) = (EpochKey::random(), file_ctx());
    let blob = seal_file(&k, &file, b"a shared note");
    let sealed = wrap(&public, &ctx(), &*k.to_bytes()).unwrap();
    let travelled = EpochKey::try_from(&unwrap(&secret, &ctx(), &sealed).unwrap()[..]).unwrap();
    let hash = Sha256::digest(&blob).into();
    assert_eq!(
        open_file(&travelled, &file, &blob, hash).unwrap(),
        b"a shared note"
    );
    // A wrap that holds something other than a key is no key.
    let junk = wrap(&public, &ctx(), &[5; 31]).unwrap();
    let junk = unwrap(&secret, &ctx(), &junk).unwrap();
    assert_eq!(EpochKey::try_from(&junk[..]).err(), Some(Error::Malformed));
}

#[test]
fn a_wrap_secret_is_zero_after_it_drops() {
    let (secret, _) = testing::wrap_pair(&[0xef; 32]);
    let (before, after) = bytes_around_drop(secret);
    assert_eq!((before, after), (vec![0xef; 32], vec![0; 32]));
}

#[test]
fn a_wrap_to_a_key_that_is_no_key_is_refused() {
    let nothing = WrapPublic(Box::new([0xff; 1216]));
    assert_eq!(wrap(&nothing, &ctx(), &[5; 32]), Err(Error::Malformed));
}

/// The base mode, KEM 0x647a, KDF 1, AEAD 3 entry of `test-vectors/pq-6433c8f.json` in the
/// rust-hpke repository, the first encryption of it. The file says where it is from.
#[test]
fn an_x_wing_wrap_matches_the_published_vector() {
    let case: serde_json::Value =
        serde_json::from_str(include_str!("vectors/rust-hpke-x-wing.json")).unwrap();
    let field = |name: &str| unhex(case[name].as_str().unwrap());
    assert_eq!(
        (
            case["kem_id"].as_u64(),
            case["kdf_id"].as_u64(),
            case["aead_id"].as_u64()
        ),
        (Some(0x647a), Some(1), Some(3))
    );
    let (secret, public) = testing::wrap_pair(&field("skRm").try_into().unwrap());
    assert_eq!(public.0.to_vec(), field("pkRm"));
    let opened = testing::open_hpke(
        &secret,
        &field("info"),
        &field("aad"),
        &field("enc"),
        &field("ct"),
    );
    assert_eq!(opened.unwrap(), field("pt"));

    // A changed byte of the encapsulated key or the ciphertext does not open.
    for (enc, ct) in [(0, 0), (0, 5)] {
        let (mut e, mut c) = (field("enc"), field("ct"));
        e[enc] ^= u8::from(ct == 0);
        c[ct] ^= u8::from(ct != 0);
        let opened = testing::open_hpke(&secret, &field("info"), &field("aad"), &e, &c);
        assert!(opened.is_err());
    }

    // An encapsulated key of the wrong length is malformed, not a panic.
    let short = field("enc")[..1119].to_vec();
    let opened = testing::open_hpke(&secret, &field("info"), &field("aad"), &short, &field("ct"));
    assert_eq!(opened, Err(Error::Malformed));
}

/// A wrap built here from the layout DESIGN.md writes, with the library alone, opens.
#[test]
fn a_wrap_is_the_layout_in_design() {
    let (secret, public) = device(1);
    let info = [
        b"brain/v1/wrap".as_slice(),
        &[1, 0],
        &[2; 16],
        &[3; 16],
        &7u32.to_be_bytes(),
    ]
    .concat();
    let key = <XWingRejectNonContrib as hpke::Kem>::PublicKey::from_bytes(&public.0[..]).unwrap();
    let (enc, ct) = single_shot_seal::<ChaCha20Poly1305, HkdfSha256, XWingRejectNonContrib>(
        &OpModeS::Base,
        &key,
        &info,
        &[5; 32],
        &[],
    )
    .unwrap();
    let ours = [&[1][..], &enc.to_bytes(), &ct].concat();
    assert_eq!(*unwrap(&secret, &ctx(), &ours).unwrap(), [5; 32]);
}

/// The kind byte of each join message is the one DESIGN.md writes: 1, 2 and 3.
#[test]
fn each_join_wrap_has_the_kind_design_writes() {
    let (secret, public) = device(1);
    let key = <XWingRejectNonContrib as hpke::Kem>::PublicKey::from_bytes(&public.0[..]).unwrap();
    for (kind, byte) in [
        (WrapKind::Challenge, 1),
        (WrapKind::Reveal, 2),
        (WrapKind::Welcome, 3),
    ] {
        let info = [
            b"brain/v1/wrap".as_slice(),
            &[1, byte],
            &[2; 16],
            &[3; 16],
            &7u32.to_be_bytes(),
        ]
        .concat();
        let (enc, ct) = single_shot_seal::<ChaCha20Poly1305, HkdfSha256, XWingRejectNonContrib>(
            &OpModeS::Base,
            &key,
            &info,
            &[5; 32],
            &[],
        )
        .unwrap();
        let ours = [&[1][..], &enc.to_bytes(), &ct].concat();
        let place = WrapCtx { kind, ..ctx() };
        assert_eq!(*unwrap(&secret, &place, &ours).unwrap(), [5; 32]);
    }
}

#[test]
fn a_seed_gives_the_same_wrap_key_every_time() {
    let (_, public) = DeviceSeed::from_bytes(&array("device_seed")).wrap_key(array("org"));
    assert_eq!(
        Sha256::digest(&public.0[..]).to_vec(),
        vector("wrap.public.sha256")
    );
}
