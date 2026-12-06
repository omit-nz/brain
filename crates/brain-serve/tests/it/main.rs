mod answers;

use std::collections::BTreeMap;

use brain_release::{Verified, check, sign};
use brain_serve::Models;
use ed25519_dalek::SigningKey;
use jiff::Timestamp;
use jiff::civil::Date;

pub const SERVICE: &str = "svc";

pub fn key() -> SigningKey {
    SigningKey::from_bytes(&[7; 32])
}

pub fn at(n: i64) -> Timestamp {
    Timestamp::from_second(n).unwrap()
}

pub fn today() -> Date {
    Date::constant(2026, 12, 6)
}

/// Counts each word as two tokens, so no count here can pass as a word count.
pub fn models() -> Models {
    Models {
        embedder: Box::new(brain_index::HashEmbedder::new(64)),
        tokens: Box::new(|text| 2 * text.split_whitespace().count()),
    }
}

pub fn release(pairs: &[(&str, &str)]) -> Verified {
    let notes: BTreeMap<String, String> = pairs
        .iter()
        .map(|(p, t)| (p.to_string(), t.to_string()))
        .collect();
    let signed = sign(None, SERVICE, notes, at(1000), &key());
    check(signed, &key().verifying_key(), SERVICE).unwrap()
}
