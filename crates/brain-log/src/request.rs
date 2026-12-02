//! A request signed by a computer's key, and one signed by the account service's ticket key. The
//! two never verify as each other: each signs a different domain string first.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use sha2::{Digest, Sha256};

use crate::{Key, Refused};

const WINDOW_MS: u64 = 300_000;

fn message(domain: &str, method: &str, path_and_query: &str, body: &[u8], at: u64) -> Vec<u8> {
    let mut m = Vec::new();
    for part in [
        domain.as_bytes(),
        method.as_bytes(),
        path_and_query.as_bytes(),
    ] {
        m.extend_from_slice(&(part.len() as u32).to_be_bytes());
        m.extend_from_slice(part);
    }
    m.extend_from_slice(&Sha256::digest(body));
    m.extend_from_slice(&at.to_be_bytes());
    m
}

fn within(at: u64, now: u64) -> bool {
    at.abs_diff(now) <= WINDOW_MS
}

fn header(who: &[u8], at: u64, sig: &[u8]) -> String {
    format!("{}.{}.{}", B64.encode(who), at, B64.encode(sig))
}

fn parts(h: &str) -> Option<(Vec<u8>, u64, Vec<u8>)> {
    let mut it = h.split('.');
    let who = B64.decode(it.next()?).ok()?;
    let at = it.next()?.parse().ok()?;
    let sig = B64.decode(it.next()?).ok()?;
    it.next().is_none().then_some((who, at, sig))
}

/// The header a computer sends: its key, the time in milliseconds and the signature.
pub fn sign(key: &SigningKey, method: &str, path_and_query: &str, body: &[u8], at: u64) -> String {
    let sig = key.sign(&message(
        "brain request v1",
        method,
        path_and_query,
        body,
        at,
    ));
    header(key.verifying_key().as_bytes(), at, &sig.to_bytes())
}

/// The key that signed, when the signature holds and the time is within five minutes of `now`.
pub fn verify(
    h: &str,
    method: &str,
    path_and_query: &str,
    body: &[u8],
    now: u64,
) -> Result<Key, Refused> {
    let (who, at, sig) = parts(h).ok_or(Refused::BadSignature)?;
    let who: [u8; 32] = who.try_into().map_err(|_| Refused::BadSignature)?;
    if !within(at, now) {
        return Err(Refused::StaleRequest);
    }
    let vk = VerifyingKey::from_bytes(&who).map_err(|_| Refused::BadSignature)?;
    let sig = Signature::from_slice(&sig).map_err(|_| Refused::BadSignature)?;
    vk.verify_strict(
        &message("brain request v1", method, path_and_query, body, at),
        &sig,
    )
    .map_err(|_| Refused::BadSignature)?;
    Ok(Key(who))
}

/// What the account service sends the relay: signed with the ticket key over a domain of its own.
pub fn sign_admin(
    key: &SigningKey,
    method: &str,
    path_and_query: &str,
    body: &[u8],
    at: u64,
) -> String {
    let sig = key.sign(&message(
        "brain relay admin v1",
        method,
        path_and_query,
        body,
        at,
    ));
    header(&[], at, &sig.to_bytes())
}

pub fn verify_admin(
    h: &str,
    method: &str,
    path_and_query: &str,
    body: &[u8],
    now: u64,
    trusted: &VerifyingKey,
) -> Result<(), Refused> {
    let (_, at, sig) = parts(h).ok_or(Refused::BadSignature)?;
    if !within(at, now) {
        return Err(Refused::StaleRequest);
    }
    let sig = Signature::from_slice(&sig).map_err(|_| Refused::BadSignature)?;
    trusted
        .verify_strict(
            &message("brain relay admin v1", method, path_and_query, body, at),
            &sig,
        )
        .map_err(|_| Refused::BadSignature)
}

/// A recovery proof: the recovery key's signature over the same request, in the same shape.
pub fn sign_recovery(
    key: &SigningKey,
    method: &str,
    path_and_query: &str,
    body: &[u8],
    at: u64,
) -> String {
    let sig = key.sign(&message(
        "brain recovery v1",
        method,
        path_and_query,
        body,
        at,
    ));
    header(key.verifying_key().as_bytes(), at, &sig.to_bytes())
}

pub fn verify_recovery(
    h: &str,
    method: &str,
    path_and_query: &str,
    body: &[u8],
    now: u64,
    recovery: &Key,
) -> Result<(), Refused> {
    let (who, at, sig) = parts(h).ok_or(Refused::BadSignature)?;
    if who != recovery.0 {
        return Err(Refused::BadSignature);
    }
    if !within(at, now) {
        return Err(Refused::StaleRequest);
    }
    let vk = VerifyingKey::from_bytes(&recovery.0).map_err(|_| Refused::BadSignature)?;
    let sig = Signature::from_slice(&sig).map_err(|_| Refused::BadSignature)?;
    vk.verify_strict(
        &message("brain recovery v1", method, path_and_query, body, at),
        &sig,
    )
    .map_err(|_| Refused::BadSignature)
}
