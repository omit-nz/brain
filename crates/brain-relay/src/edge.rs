//! The Worker shell's decisions, kept here so they are tested without a Worker: what is checked
//! before an object is made, how much of a body is read, what a reply of blobs holds, what a
//! socket is pushed and when a delivery is tried again.

use std::collections::HashSet;

use ed25519_dalek::VerifyingKey;

use brain_wire::{
    Got, Head, Id, MOST_BLOB_BYTES, MOST_BLOBS, MOST_RECEIPT_BYTES, Refused, Request,
};

use crate::front::admit;
use crate::join::MESSAGE_CAP;
use crate::route::{Route, What, route};

/// The route of a request from outside, once its ticket admits it. No object is made for one that
/// fails. What objects tell each other has no route, so nothing outside can send it.
pub fn check(req: &Request, ticket_key: &VerifyingKey, now_ms: u64) -> Result<Route, Refused> {
    let route = route(req)?;
    admit(req, &route, ticket_key, now_ms)?;
    Ok(route)
}

/// The most of a body that is read for a route: what the largest request it takes encodes to.
pub fn body_cap(what: What) -> usize {
    match what {
        What::PostBlobs => MOST_BLOB_BYTES + 4 + 4 * MOST_BLOBS,
        What::GetBlobs => 4 + 32 * MOST_BLOBS,
        What::PostRemoved => MOST_RECEIPT_BYTES + 4,
        What::PostJoin
        | What::PostChallenge(_)
        | What::PostReveal(_)
        | What::PostWelcome(_)
        | What::PostDone(_) => MESSAGE_CAP + 64,
        _ => MOST_BLOB_BYTES,
    }
}

/// The reply to `POST /b/get`: the blobs of `asked`, in order and each once, while they fit, and
/// the hashes of the rest. `found` is what R2 has under each of `held`.
pub fn got(asked: &[[u8; 32]], held: &[[u8; 32]], found: Vec<Option<Vec<u8>>>) -> Got {
    let mut found: Vec<_> = held.iter().zip(found).collect();
    let (mut blobs, mut omitted, mut bytes) = (Vec::new(), Vec::new(), 0);
    let mut seen = HashSet::new();
    for hash in asked.iter().filter(|hash| seen.insert(**hash)) {
        let blob = found
            .iter_mut()
            .find(|(held, _)| *held == hash)
            .and_then(|(_, blob)| blob.take());
        match blob {
            Some(blob) if bytes + blob.len() <= MOST_BLOB_BYTES => {
                bytes += blob.len();
                blobs.push(blob);
            }
            _ => omitted.push(*hash),
        }
    }
    Got { blobs, omitted }
}

/// The heads of `after` that a socket told `before` has not been told.
pub fn changed(before: &[(Id, Head)], after: &[(Id, Head)]) -> Vec<(Id, Head)> {
    after
        .iter()
        .filter(|head| !before.contains(head))
        .copied()
        .collect()
}

/// How long after the nth failure in a row a delivery is tried again: 1 s, doubling to 60 s.
pub fn retry_after_ms(failures: u32) -> u64 {
    1000u64
        .saturating_mul(1 << failures.saturating_sub(1).min(16))
        .min(60_000)
}
