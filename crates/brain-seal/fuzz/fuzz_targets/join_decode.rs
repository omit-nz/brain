#![no_main]

use brain_seal::Canonical;
use brain_seal::codes::RecoveryCode;
use brain_seal::join::{Challenge, Reveal, SignedWelcome};

/// What a relay or a typing hand can hand the decoders of joining. Each value that reads has one
/// spelling, so it writes back as it was read.
fn one_spelling<T: Canonical>(data: &[u8]) {
    if let Ok(value) = T::from_bytes(data) {
        assert_eq!(value.to_bytes(), data);
    }
}

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    one_spelling::<Challenge>(data);
    one_spelling::<Reveal>(data);
    one_spelling::<SignedWelcome>(data);
    if let Ok(typed) = std::str::from_utf8(data)
        && let Ok(kit) = RecoveryCode::parse(typed)
    {
        let again = RecoveryCode::parse(&kit.to_text()).expect("its own text");
        assert_eq!(again.to_text(), kit.to_text());
    }
});
