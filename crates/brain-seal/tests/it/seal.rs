use brain_seal::testing;
use brain_seal::{
    BackCtx, EpochKey, Error, FileCtx, open_back_link, open_file, open_payload, pad, padded_len,
    seal_back_link, seal_file, seal_payload, unpad,
};
use sha2::{Digest, Sha256};
use zeroize::ZeroizeOnDrop;

const HEADER: &[u8] = b"an entry header";
/// The epoch of the old key a back link holds.
const FROM: u32 = 6;

fn key(n: u8) -> EpochKey {
    EpochKey::from_bytes(&[n; 32])
}

fn file() -> FileCtx {
    FileCtx {
        org: [2; 16],
        log: [3; 16],
        epoch: 7,
        file_id: [4; 16],
    }
}

fn back() -> BackCtx {
    BackCtx {
        org: [2; 16],
        log: [3; 16],
        epoch: 7,
    }
}

fn hash(blob: &[u8]) -> [u8; 32] {
    Sha256::digest(blob).into()
}

/// Opens a blob as if the signed payload named exactly these bytes, so what is inside it judges.
fn open_as_listed(key: &EpochKey, ctx: &FileCtx, blob: &[u8]) -> Result<Vec<u8>, Error> {
    open_file(key, ctx, blob, hash(blob))
}

#[test]
fn padding_follows_padme_with_a_floor() {
    assert_eq!(padded_len(0), 4096);
    assert_eq!(padded_len(1), 4096);
    assert_eq!(padded_len(4096), 4096);
    assert_eq!(padded_len(4097), 4352);
    assert_eq!(padded_len(1_000_000), 1_015_808);
}

#[test]
fn padded_bytes_have_one_spelling() {
    let padded = pad(b"note");
    assert_eq!(padded.len(), 4096);
    assert_eq!(padded[..8], [0, 0, 0, 4, b'n', b'o', b't', b'e']);
    assert_eq!(unpad(&padded).unwrap(), b"note");
    // 4093 bytes and the length prefix pass the floor.
    assert_eq!(pad(&[1; 4093]).len(), 4352);
    assert_eq!(unpad(&pad(&[1; 4093])).unwrap(), [1; 4093]);

    let mut dirty = padded.clone();
    dirty[4095] = 1;
    let mut past_the_end = padded.clone();
    past_the_end[..4].copy_from_slice(&u32::MAX.to_be_bytes());
    let mut long = padded.clone();
    long.push(0);
    for bad in [&dirty, &past_the_end, &long, &padded[..4095].to_vec()] {
        assert_eq!(unpad(bad), Err(Error::Malformed));
    }
    assert_eq!(unpad(&[0, 0]), Err(Error::Malformed));
}

#[test]
fn a_one_byte_note_and_a_four_thousand_byte_note_store_the_same_size() {
    let key = key(1);
    let one = seal_file(&key, &file(), b"a");
    let many = seal_file(&key, &file(), &[b'a'; 4000]);
    // Suite, file nonce, commitment, the padded note and the tag.
    assert_eq!(one.len(), 1 + 32 + 32 + 4096 + 16);
    assert_eq!(one.len(), many.len());
    let one = seal_payload(&key, HEADER, b"a");
    assert_eq!(one.len(), 1 + 24 + 32 + 4096 + 16);
    assert_eq!(one.len(), seal_payload(&key, HEADER, &[b'a'; 4000]).len());
}

#[test]
fn a_blob_opens_only_in_its_place() {
    let (k, ctx) = (key(1), file());
    let blob = seal_file(&k, &ctx, b"a note");
    assert_eq!(open_as_listed(&k, &ctx, &blob).unwrap(), b"a note");

    let elsewhere = [
        FileCtx {
            org: [9; 16],
            ..ctx
        },
        FileCtx {
            log: [9; 16],
            ..ctx
        },
        FileCtx { epoch: 8, ..ctx },
        FileCtx {
            file_id: [9; 16],
            ..ctx
        },
    ];
    for other in elsewhere {
        assert_eq!(open_as_listed(&k, &other, &blob), Err(Error::Commitment));
    }
    assert_eq!(open_as_listed(&key(9), &ctx, &blob), Err(Error::Commitment));
    for at in 0..blob.len() {
        let mut flipped = blob.clone();
        flipped[at] ^= 1;
        let refused = match at {
            0 => Error::Suite,
            // The file nonce and the commitment.
            1..65 => Error::Commitment,
            _ => Error::Open,
        };
        assert_eq!(
            open_as_listed(&k, &ctx, &flipped),
            Err(refused),
            "byte {at}"
        );
    }
    for cut in [0, 1, 32, 64] {
        assert_eq!(
            open_as_listed(&k, &ctx, &blob[..cut]),
            Err(Error::Malformed),
            "{cut} bytes"
        );
    }
}

#[test]
fn a_blob_that_opens_but_is_not_padded_is_refused() {
    let (k, ctx) = (key(1), file());
    let padded = pad(b"a note");
    let mut dirty = padded.clone();
    *dirty.last_mut().unwrap() = 1;
    let mut longer = padded.clone();
    longer[..4].copy_from_slice(&5000u32.to_be_bytes());
    let mut off_the_bucket = padded.clone();
    off_the_bucket.push(0);
    // Each is sealed correctly, so the tag and the commitment hold and only the padding is wrong.
    for bad in [&b"a note"[..], &[], &dirty, &longer, &off_the_bucket] {
        let blob = testing::seal_file_raw(&k, &ctx, [5; 32], bad);
        assert_eq!(open_as_listed(&k, &ctx, &blob), Err(Error::Malformed));
    }
    let blob = testing::seal_file_raw(&k, &ctx, [5; 32], &padded);
    assert_eq!(open_as_listed(&k, &ctx, &blob).unwrap(), b"a note");
}

#[test]
fn a_relay_that_serves_another_version_is_refused() {
    let (k, ctx) = (key(1), file());
    let old = seal_file(&k, &ctx, b"the first version");
    let new = seal_file(&k, &ctx, b"the second version");
    assert_eq!(open_file(&k, &ctx, &old, hash(&new)), Err(Error::Hash));
    // The hash is checked first: nothing else about the bytes is read.
    assert_eq!(open_file(&k, &ctx, &[], hash(&new)), Err(Error::Hash));
}

#[test]
fn a_hash_that_differs_in_one_byte_is_not_the_blob() {
    let (k, ctx) = (key(1), file());
    let blob = seal_file(&k, &ctx, b"a note");
    // Only the first or only the last byte of the hash differs, so the whole hash is compared.
    for at in [0, 31] {
        let mut expected = hash(&blob);
        expected[at] ^= 1;
        assert_eq!(
            open_file(&k, &ctx, &blob, expected),
            Err(Error::Hash),
            "byte {at}"
        );
    }
    assert_eq!(open_file(&k, &ctx, &blob, hash(&blob)).unwrap(), b"a note");
}

#[test]
fn the_same_note_sealed_twice_differs_everywhere() {
    let (k, ctx) = (key(1), file());
    let a = seal_file(&k, &ctx, b"the same note");
    let b = seal_file(&k, &ctx, b"the same note");
    let runs: std::collections::HashSet<&[u8]> = a[1..].windows(16).collect();
    assert!(b[1..].windows(16).all(|w| !runs.contains(w)));
}

#[test]
fn one_payload_sealed_twice_under_one_header_differs() {
    let k = key(1);
    let a = seal_payload(&k, HEADER, b"an operation");
    let b = seal_payload(&k, HEADER, b"an operation");
    assert_ne!(a[1..25], b[1..25], "the nonce");
    assert_ne!(a[25..57], b[25..57], "the commitment");
    assert_ne!(a[57..], b[57..], "the ciphertext");
    assert_eq!(open_payload(&k, HEADER, &b).unwrap(), b"an operation");
    assert_eq!(
        open_payload(&k, b"another header", &b),
        Err(Error::Commitment)
    );
}

#[test]
fn a_payload_or_back_link_opens_under_one_key_only() {
    let (k, old) = (key(1), key(5));
    let payload = seal_payload(&k, HEADER, b"an operation");
    let link = seal_back_link(&k, &back(), FROM, &old);
    // Suite, from_epoch, nonce, commitment, the 32 byte key and the tag: a back link is not padded.
    assert_eq!(link.len(), 1 + 4 + 24 + 32 + 32 + 16);
    assert_eq!(link[1..5], FROM.to_be_bytes());

    let (from_epoch, opened) = open_back_link(&k, &back(), &link).unwrap();
    assert_eq!(from_epoch, FROM);
    assert_eq!(
        open_payload(&opened, HEADER, &seal_payload(&old, HEADER, b"x")).unwrap(),
        b"x"
    );
    let elsewhere = [
        BackCtx {
            org: [9; 16],
            ..back()
        },
        BackCtx {
            log: [9; 16],
            ..back()
        },
        BackCtx { epoch: 8, ..back() },
    ];
    for other in elsewhere {
        assert_eq!(
            open_back_link(&k, &other, &link).err(),
            Some(Error::Commitment)
        );
    }

    type Open<'a> = &'a dyn Fn(&EpochKey, &[u8]) -> Option<Error>;
    let as_payload: Open = &|k, b| open_payload(k, HEADER, b).err();
    let as_link: Open = &|k, b| open_back_link(k, &back(), b).err();
    // Where the random bytes start: after the suite, and in a back link after from_epoch.
    for (sealed, open, random) in [(&payload, as_payload, 1), (&link, as_link, 5)] {
        let commitment = random + 24;
        let ciphertext = commitment + 32;
        assert_eq!(open(&key(9), sealed), Some(Error::Commitment));
        for (at, refused) in [
            (0, Error::Suite),
            (random, Error::Commitment),
            (ciphertext - 1, Error::Commitment),
            (ciphertext, Error::Open),
        ] {
            let mut changed = sealed.clone();
            changed[at] ^= 1;
            assert_eq!(open(&k, &changed), Some(refused), "byte {at}");
        }
        assert_eq!(open(&k, &sealed[..ciphertext - 1]), Some(Error::Malformed));
    }
    // A link that names another epoch than it was sealed for is another place.
    for at in 1..5 {
        let mut renamed = link.clone();
        renamed[at] ^= 1;
        assert_eq!(
            open_back_link(&k, &back(), &renamed).err(),
            Some(Error::Commitment),
            "from_epoch byte {at}"
        );
    }
}

#[test]
fn a_payload_that_opens_but_is_not_padded_is_refused() {
    let k = key(1);
    let padded = pad(b"an operation");
    let mut dirty = padded.clone();
    *dirty.last_mut().unwrap() = 1;
    let mut longer = padded.clone();
    longer[..4].copy_from_slice(&5000u32.to_be_bytes());
    let mut off_the_bucket = padded.clone();
    off_the_bucket.push(0);
    // Each is sealed correctly, so the tag and the commitment hold and only the padding is wrong.
    for bad in [&b"an operation"[..], &[], &dirty, &longer, &off_the_bucket] {
        let sealed = testing::seal_payload_raw(&k, [5; 24], HEADER, bad);
        assert_eq!(open_payload(&k, HEADER, &sealed), Err(Error::Malformed));
    }
    let sealed = testing::seal_payload_raw(&k, [5; 24], HEADER, &padded);
    assert_eq!(open_payload(&k, HEADER, &sealed).unwrap(), b"an operation");
}

#[test]
fn a_back_link_that_holds_no_key_is_refused() {
    let k = key(1);
    for held in [&[5u8; 31][..], &[5; 33]] {
        let link = testing::seal_back_link(&k, [6; 24], &back(), FROM, held);
        assert_eq!(
            open_back_link(&k, &back(), &link).err(),
            Some(Error::Malformed)
        );
    }
}

/// The values written in DESIGN.md, one `name = hex` to a line.
fn vector(name: &str) -> Vec<u8> {
    let hex = include_str!("../../DESIGN.md")
        .lines()
        .find_map(|line| line.strip_prefix(name)?.trim_start().strip_prefix("= "))
        .unwrap_or_else(|| panic!("DESIGN.md names no {name}"));
    (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap())
        .collect()
}

fn array<const N: usize>(name: &str) -> [u8; N] {
    vector(name).try_into().unwrap()
}

/// `sealed` is the bytes DESIGN.md writes: their length, their first bytes, their tag and the
/// SHA-256 of them all.
fn is_as_written(name: &str, sealed: &[u8]) {
    let written = |part: &str| vector(&format!("{name}.{part}"));
    let length = written("length")
        .iter()
        .fold(0, |n, &b| n * 256 + usize::from(b));
    assert_eq!(sealed.len(), length, "{name}.length");
    let start = written("start");
    assert_eq!(sealed[..start.len()], start, "{name}.start");
    assert_eq!(sealed[sealed.len() - 16..], written("tag"), "{name}.tag");
    assert_eq!(hash(sealed).to_vec(), written("sha256"), "{name}.sha256");
}

#[test]
fn the_published_vectors_open() {
    let k = EpochKey::from_bytes(&array("epoch_key"));
    let ctx = FileCtx {
        org: array("org"),
        log: array("log"),
        epoch: u32::from_be_bytes(array("epoch")),
        file_id: array("file_id"),
    };
    let link_ctx = BackCtx {
        org: ctx.org,
        log: ctx.log,
        epoch: ctx.epoch,
    };
    let from_epoch = u32::from_be_bytes(array("from_epoch"));
    let plain = vector("plain");
    let header = vector("header");

    let blob = testing::seal_file(&k, &ctx, array("file_nonce"), &plain);
    is_as_written("file", &blob);
    assert_eq!(open_as_listed(&k, &ctx, &blob).unwrap(), plain);

    let payload = testing::seal_payload(&k, array("nonce"), &header, &plain);
    is_as_written("payload", &payload);
    assert_eq!(open_payload(&k, &header, &payload).unwrap(), plain);

    let old = vector("old_epoch_key");
    let link = testing::seal_back_link(&k, array("nonce"), &link_ctx, from_epoch, &old);
    is_as_written("back", &link);
    let (opened_from, opened) = open_back_link(&k, &link_ctx, &link).unwrap();
    assert_eq!(opened_from, from_epoch);
    let expected = EpochKey::from_bytes(&old.try_into().unwrap());
    assert_eq!(
        testing::seal_payload(&opened, [0; 24], HEADER, b"x"),
        testing::seal_payload(&expected, [0; 24], HEADER, b"x")
    );
}

/// draft-irtf-cfrg-xchacha-03, appendix A.3.1.
#[test]
fn the_primitives_match_published_vectors() {
    let plain = b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it.";
    let aad = [
        0x50, 0x51, 0x52, 0x53, 0xc0, 0xc1, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7,
    ];
    let key: [u8; 32] = std::array::from_fn(|i| 0x80 + i as u8);
    let nonce: [u8; 24] = std::array::from_fn(|i| 0x40 + i as u8);
    let sealed = testing::aead_seal(&key, &nonce, &aad, plain);
    assert_eq!(
        hex(&sealed),
        "bd6d179d3e83d43b9576579493c0e939572a1700252bfaccbed2902c21396cbb\
         731c7f1b0b4aa6440bf3a82f4eda7e39ae64c6708c54c216cb96b72e1213b452\
         2f8c9ba40db5d945b11b69b982c1bb9e3f3fac2bc369488f76b2383565d3fff9\
         21f9664c97637da9768812f615c68b13b52ec0875924c1c7987947deafd8780a\
         cf49"
    );
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn keys_zero_on_drop() {
    fn zeroed<T: ZeroizeOnDrop>() {}
    zeroed::<EpochKey>();
    // HKDF keeps the epoch key's pseudorandom key as the state of its hash, so that must clear too.
    zeroed::<Sha256>();
}

/// The bytes of `value` before and after it is dropped in place and read back from where it was.
fn bytes_around_drop<T>(value: T) -> (Vec<u8>, Vec<u8>) {
    let mut slot = std::mem::ManuallyDrop::new(value);
    let at = std::ptr::from_ref::<T>(&slot).cast::<u8>();
    let read = || -> Vec<u8> {
        // SAFETY: `slot` owns these bytes until the test ends, and `T` has no padding here.
        (0..size_of::<T>())
            .map(|i| unsafe { at.add(i).read_volatile() })
            .collect()
    };
    let before = read();
    // SAFETY: the value is dropped once and not used again.
    unsafe { std::mem::ManuallyDrop::drop(&mut slot) };
    (before, read())
}

/// The marker trait would hold with a field skipped or a drop left out of the way, so the bytes are
/// read back.
#[test]
fn an_epoch_key_is_zero_after_it_drops() {
    let (before, after) = bytes_around_drop(key(0xab));
    assert_eq!(before, [0xab; 32]);
    assert_eq!(after, [0; 32]);
}

#[test]
fn secrets_do_not_print() {
    assert_eq!(format!("{:?}", key(171)), "EpochKey(..)");
}

#[test]
fn two_random_keys_are_not_one_key() {
    let sealed = seal_payload(&EpochKey::random(), HEADER, b"x");
    assert_eq!(
        open_payload(&EpochKey::random(), HEADER, &sealed),
        Err(Error::Commitment)
    );
}

#[test]
fn one_back_link_sealed_twice_differs() {
    let (k, old) = (key(1), key(5));
    let a = seal_back_link(&k, &back(), FROM, &old);
    let b = seal_back_link(&k, &back(), FROM, &old);
    assert_ne!(a[5..29], b[5..29], "the nonce");
    assert_ne!(a[29..61], b[29..61], "the commitment");
    assert_ne!(a[61..], b[61..], "the ciphertext");
}

#[test]
fn a_length_near_the_top_of_u64_pads_without_overflow() {
    // Rounded up to a multiple of 2^57, 2^63 + 1 still fits; the top two lengths do not, and stay
    // at u64::MAX, which covers them.
    assert_eq!(padded_len((1 << 63) + 1), (1 << 63) + (1 << 57));
    assert_eq!(padded_len(u64::MAX - 1), u64::MAX);
    assert_eq!(padded_len(u64::MAX), u64::MAX);
    for n in [
        0,
        1,
        4095,
        4096,
        4097,
        1 << 20,
        1 << 40,
        (1 << 63) - 1,
        1 << 63,
    ] {
        let padded = padded_len(n);
        assert!(padded >= n && padded >= 4096, "{n} became {padded}");
    }
}

#[test]
fn an_epoch_key_leaves_as_bytes_and_comes_back() {
    let (k, ctx) = (EpochKey::random(), file());
    let blob = seal_file(&k, &ctx, b"a note");
    let bytes = k.to_bytes();
    let back = EpochKey::from_bytes(&bytes);
    assert_eq!(open_as_listed(&back, &ctx, &blob).unwrap(), b"a note");
    // What an unwrapped key is: a slice, taken only at 32 bytes.
    let again = EpochKey::try_from(&bytes[..]).unwrap();
    assert_eq!(open_as_listed(&again, &ctx, &blob).unwrap(), b"a note");
    for bad in [&bytes[..31], &[bytes.as_slice(), &[0]].concat()[..], &[]] {
        assert_eq!(EpochKey::try_from(bad).err(), Some(Error::Malformed));
    }
    assert_eq!(*key(5).to_bytes(), [5; 32]);
}
