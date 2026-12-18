#![no_main]

use arbitrary::Arbitrary;
use brain_seal::{DeviceSeed, Error, WrapCtx, WrapKind, unwrap, wrap};

#[path = "../mutated.rs"]
mod mutated;

#[derive(Debug, Arbitrary)]
struct Input {
    key: Vec<u8>,
    mutated: mutated::Mutated,
}

libfuzzer_sys::fuzz_target!(|input: Input| {
    let (secret, public) = DeviceSeed::from_bytes(&[1; 32]).wrap_key([2; 16]);
    let ctx = WrapCtx {
        kind: WrapKind::LogKey,
        org: [2; 16],
        log: [3; 16],
        epoch: 7,
    };
    let wrapped = wrap(&public, &ctx, &input.key).unwrap();
    let bytes = input.mutated.apply(&wrapped);
    let opened = unwrap(&secret, &ctx, &bytes);
    if bytes == wrapped {
        assert_eq!(opened.as_deref().map(Vec::as_slice), Ok(&input.key[..]));
    } else {
        // A wrap is authenticated whole, and a refusal says why and nothing more.
        assert!(matches!(
            opened,
            Err(Error::Suite | Error::Malformed | Error::Decapsulation | Error::Open)
        ));
    }
});
