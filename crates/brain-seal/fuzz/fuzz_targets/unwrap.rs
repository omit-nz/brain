#![no_main]

use brain_seal::{DeviceSeed, WrapCtx, WrapKind, unwrap};

libfuzzer_sys::fuzz_target!(|wrapped: &[u8]| {
    let (secret, _) = DeviceSeed::from_bytes(&[1; 32]).wrap_key([2; 16]);
    let ctx = WrapCtx {
        kind: WrapKind::LogKey,
        org: [2; 16],
        log: [3; 16],
        epoch: 7,
    };
    let _ = unwrap(&secret, &ctx, wrapped);
});
