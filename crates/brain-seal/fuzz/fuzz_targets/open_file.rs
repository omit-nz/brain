#![no_main]

use brain_seal::{EpochKey, FileCtx, open_file};
use sha2::{Digest, Sha256};

libfuzzer_sys::fuzz_target!(|blob: &[u8]| {
    let ctx = FileCtx {
        org: [2; 16],
        log: [3; 16],
        epoch: 7,
        file_id: [4; 16],
    };
    // The hash the bytes really have, so what is inside them is read.
    let hash = Sha256::digest(blob).into();
    let _ = open_file(&EpochKey::from_bytes(&[1; 32]), &ctx, blob, hash);
});
