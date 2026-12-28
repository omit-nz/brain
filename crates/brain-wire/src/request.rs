//! A request signed by a computer's access key. The signature travels in one header:
//! `key.time.nonce.signature`, the bytes in unpadded base64url and the time in decimal
//! milliseconds.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use ed25519_dalek::{Signer, SigningKey};
use sha2::{Digest, Sha256};

use crate::{Refused, Wire};

/// How far a request's time may be from the relay's own, either way.
pub const FRESH_MS: u64 = 60_000;

/// The most bytes of one entry, which the relay refuses past and a client packs under.
pub const MOST_ENTRY_BYTES: usize = 524_288;

/// The most bytes of blobs in one request, up or down.
pub const MOST_BLOB_BYTES: usize = 2_097_152;

/// The most blobs in one request, up or down.
pub const MOST_BLOBS: usize = 500;

/// The most bytes of a removed computer's sealed receipt.
pub const MOST_RECEIPT_BYTES: usize = 8192;

/// The most keys a log's list holds, removed ones among them, so that a report of it fits one row
/// of the relay's storage.
pub const MOST_KEYS: usize = 10_000;

/// The header that carries a request's signature; its name matches in any case.
pub const SIGNATURE_HEADER: &str = "brain-signature";

const DOMAIN: &[u8] = b"brain request v1";

tagged! {
    pub enum Method {
        Get = 0,
        Post = 1,
        Delete = 2,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub method: Method,
    /// The path with its query.
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

/// What is signed: the method, path, body, time and nonce, and no other header.
fn message(req: &Request, ts_ms: u64, nonce: [u8; 16]) -> Vec<u8> {
    let mut out = Vec::new();
    DOMAIN.to_vec().put(&mut out);
    req.method.put(&mut out);
    req.path.put(&mut out);
    <[u8; 32]>::from(Sha256::digest(&req.body)).put(&mut out);
    ts_ms.put(&mut out);
    nonce.put(&mut out);
    out
}

/// The value of the signature header for this request.
pub fn sign_request(key: &SigningKey, req: &Request, ts_ms: u64, nonce: [u8; 16]) -> String {
    let signature = key.sign(&message(req, ts_ms, nonce));
    format!(
        "{}.{ts_ms}.{}.{}",
        B64.encode(key.verifying_key().as_bytes()),
        B64.encode(nonce),
        B64.encode(signature.to_bytes())
    )
}

fn array<const N: usize>(text: &str) -> Option<[u8; N]> {
    B64.decode(text).ok()?.try_into().ok()
}

struct Header {
    key: [u8; 32],
    ts_ms: u64,
    nonce: [u8; 16],
    signature: [u8; 64],
}

fn parse(header: &str) -> Option<Header> {
    let mut parts = header.split('.');
    let key = array(parts.next()?)?;
    let time = parts.next()?;
    let ts_ms = time.parse().ok().filter(|t: &u64| t.to_string() == time)?;
    let nonce = array(parts.next()?)?;
    let signature = array(parts.next()?)?;
    let header = Header {
        key,
        ts_ms,
        nonce,
        signature,
    };
    parts.next().is_none().then_some(header)
}

/// The key that signed and its nonce, which the caller refuses a second time.
pub fn verify_request(req: &Request, now_ms: u64) -> Result<([u8; 32], [u8; 16]), Refused> {
    let mut found = req
        .headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case(SIGNATURE_HEADER));
    let (Some((_, header)), None) = (found.next(), found.next()) else {
        return Err(Refused::BadSignature);
    };
    let Header {
        key,
        ts_ms,
        nonce,
        signature,
    } = parse(header).ok_or(Refused::BadSignature)?;
    if ts_ms.abs_diff(now_ms) > FRESH_MS {
        return Err(Refused::Stale);
    }
    crate::verify_raw(&key, &message(req, ts_ms, nonce), &signature)?;
    Ok((key, nonce))
}
