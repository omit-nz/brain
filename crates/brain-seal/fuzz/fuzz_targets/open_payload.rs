#![no_main]

use brain_seal::{BackCtx, EpochKey, open_back_link, open_payload};

libfuzzer_sys::fuzz_target!(|sealed: &[u8]| {
    let key = EpochKey::from_bytes([1; 32]);
    let ctx = BackCtx {
        org: [2; 16],
        log: [3; 16],
        epoch: 7,
    };
    let _ = open_payload(&key, b"an entry header", sealed);
    let _ = open_back_link(&key, &ctx, sealed);
});
