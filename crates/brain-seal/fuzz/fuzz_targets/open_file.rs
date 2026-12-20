#![no_main]

use brain_seal::testing;
use brain_seal::{EpochKey, Error, FileCtx, open_file, pad};
use arbitrary::Arbitrary;
use sha2::{Digest, Sha256};

#[path = "../mutated.rs"]
mod mutated;

#[derive(Debug, Arbitrary)]
struct Input {
    plain: Vec<u8>,
    /// Sealed as it is, with no pad of `pad`'s making.
    raw: bool,
    mutated: mutated::Mutated,
}

libfuzzer_sys::fuzz_target!(|input: Input| {
    let key = EpochKey::from_bytes(&[1; 32]);
    let ctx = FileCtx {
        org: [2; 16],
        log: [3; 16],
        epoch: 7,
        file_id: [4; 16],
    };
    let sealed = if input.raw {
        testing::seal_file_raw(&key, &ctx, [5; 32], &input.plain)
    } else {
        testing::seal_file(&key, &ctx, [5; 32], &input.plain)
    };
    let blob = input.mutated.apply(&sealed);
    // The hash the bytes really have, so what is inside them is read.
    let opened = open_file(&key, &ctx, &blob, Sha256::digest(&blob).into());
    if blob != sealed {
        assert!(opened.is_err());
    } else if input.raw {
        // What opens is the one spelling of what it holds; anything else is a bad pad.
        match opened {
            Ok(plain) => assert_eq!(pad(&plain), input.plain),
            Err(e) => assert_eq!(e, Error::Malformed),
        }
    } else {
        assert_eq!(opened.as_deref(), Ok(&input.plain[..]));
    }
});
