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

/// The rate limit every request counts against, and the tighter one of `POST /join`, both by
/// address: a ticket names only the organisation, so the relay cannot count by holder.
pub const LIMIT: &str = "RELAY_LIMIT";
pub const JOIN_LIMIT: &str = "JOIN_LIMIT";

/// What the Worker does with a request from outside before it makes an object: counts it against
/// its address, checks it, and counts a join once more. `allow` asks the named limit for the key.
pub async fn front<E>(
    req: &Request,
    address: &str,
    ticket_key: &VerifyingKey,
    now_ms: u64,
    allow: impl AsyncFn(&'static str, String) -> Result<bool, E>,
) -> Result<Result<Route, Refused>, E> {
    if !allow(LIMIT, limit_key(address)).await? {
        return Ok(Err(Refused::Rate));
    }
    let route = match check(req, ticket_key, now_ms) {
        Ok(route) => route,
        Err(refused) => return Ok(Err(refused)),
    };
    if route.what == What::PostJoin && !allow(JOIN_LIMIT, limit_key(address)).await? {
        return Ok(Err(Refused::Rate));
    }
    Ok(Ok(route))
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
        | What::PostDone(_)
        | What::PostRefuse(_)
        | What::HoldJoin(_)
        | What::PostRecovery => MESSAGE_CAP + 64,
        // A read sends nothing.
        What::GetEntries
        | What::GetAccess
        | What::GetRemoved
        | What::Socket
        | What::GetJoinList
        | What::GetJoin(_)
        | What::GetRecovery => 0,
        What::PostEntries => MOST_BLOB_BYTES,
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

/// The hash in a blob's R2 key, `o/{org}/b/{sha256}`.
pub fn hash_of_key(key: &str) -> Option<[u8; 32]> {
    let hex = key.rsplit_once('/')?.1;
    if hex.len() != 64 || !hex.is_ascii() {
        return None;
    }
    let mut hash = [0; 32];
    for (byte, pair) in hash.iter_mut().zip(hex.as_bytes().chunks(2)) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(hash)
}

/// The rate limit's key for a client's address: an IPv6 address cut to its /64, which one
/// machine or network usually holds whole; IPv4 as it is, also when it arrives mapped in IPv6.
pub fn limit_key(address: &str) -> String {
    match address.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V6(v6)) => match v6.to_ipv4_mapped() {
            Some(v4) => v4.to_string(),
            None => {
                let s = v6.segments();
                format!("{:x}:{:x}:{:x}:{:x}::/64", s[0], s[1], s[2], s[3])
            }
        },
        _ => address.to_string(),
    }
}

/// The heads of `after` that a socket told `before` has not been told.
pub fn changed(before: &[(Id, Head)], after: &[(Id, Head)]) -> Vec<(Id, Head)> {
    after
        .iter()
        .filter(|head| !before.contains(head))
        .copied()
        .collect()
}

/// Whether the alarm is set for now, given the newest queued message before a request and after
/// it, and whether an alarm is set. New debt is sent at once; old debt keeps the alarm it has, so
/// a retry keeps its delay, and gets one if it has none.
pub fn send_now(newest_before: Option<u64>, newest: Option<u64>, alarm_set: bool) -> bool {
    newest.is_some() && (newest > newest_before || !alarm_set)
}

/// How long after the nth failure in a row a delivery is tried again: 1 s, doubling to 60 s.
pub fn retry_after_ms(failures: u32) -> u64 {
    1000u64
        .saturating_mul(1 << failures.saturating_sub(1).min(16))
        .min(60_000)
}
