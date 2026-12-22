#![no_main]

use brain_seal::{pad, unpad};

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| {
    assert_eq!(unpad(&pad(bytes)).as_deref(), Ok(bytes));
    // Whatever opens is the one spelling of what it holds.
    if let Ok(plain) = unpad(bytes) {
        assert_eq!(pad(&plain), bytes);
    }
});
