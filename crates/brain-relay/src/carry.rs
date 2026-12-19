//! Blob bytes go through the front Worker, which holds R2; the object judges and records. These
//! are the two orders of that, with what they do handed in, so each rule is tested without a
//! Worker: no byte is stored or read before the object approves, only approved blobs are stored,
//! and nothing is recorded until every put succeeded.
//!
//! The object is asked once a request: a key cut while its bytes are moving finishes that one.

use std::collections::HashSet;

use brain_wire::{Blobs, Got, Id, MOST_BLOB_BYTES, Refused, Stored, Want, Wire};

use crate::edge::got;
use crate::handle::{Then, blob_key};

/// R2 operations in flight at once.
pub const AT_ONCE: usize = 6;

/// The object's answer to a blob request: an approval only with status 200, and `None` for what
/// is to be passed on to the caller.
pub fn approved(status: u16, body: &[u8]) -> Option<Result<Stored, Refused>> {
    (status == 200).then(|| Stored::from_bytes(body))
}

/// What the object tells the front Worker it has approved: the hashes of the blobs to store, or of
/// those the log holds and the caller may read. `None` when the answer is not about blobs.
pub fn approval(then: &Then) -> Option<Stored> {
    let hashes = match then {
        Then::PutBlobs(blobs) => blobs.iter().map(|blob| blob.sha256()).collect(),
        Then::GetBlobs(keys) => keys.iter().filter_map(|key| hash_of_key(key)).collect(),
        Then::Reply(_) | Then::Socket => return None,
    };
    Some(Stored { hashes })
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

/// `POST /b`: asks, stores what was approved, then has it recorded. `ask` answers with the
/// object's approval or the reply that refuses.
pub async fn store<R, E: From<Refused>>(
    org: Id,
    body: Vec<u8>,
    ask: impl AsyncFnOnce(&[u8]) -> Result<Result<Stored, R>, E>,
    put: impl AsyncFnOnce(Vec<crate::Blob>) -> Result<(), E>,
    record: impl AsyncFnOnce(&Stored) -> Result<(), E>,
) -> Result<Result<Stored, R>, E> {
    let approved = match ask(&body).await? {
        Ok(approved) => approved,
        Err(reply) => return Ok(Err(reply)),
    };
    // Each blob's hash is made here from its bytes: what the object did not name is not stored.
    let mut wanted: HashSet<_> = approved.hashes.iter().copied().collect();
    let blobs: Vec<_> = Blobs::from_bytes(&body)?
        .blobs
        .into_iter()
        .map(|bytes| crate::Blob::new(org, bytes))
        .filter(|blob| wanted.remove(&blob.sha256()))
        .collect();
    drop(body);
    // What is recorded is what was put, whatever else the approval names.
    let stored = Stored {
        hashes: blobs.iter().map(crate::Blob::sha256).collect(),
    };
    put(blobs).await?;
    record(&stored).await?;
    Ok(Ok(stored))
}

/// `POST /b/get`: asks, then reads what was approved. `read` returns, for each key it gets to, the
/// bytes it will send; `got` names every other hash of the request as omitted.
pub async fn fetch<R, E: From<Refused>>(
    org: Id,
    body: &[u8],
    ask: impl AsyncFnOnce(&[u8]) -> Result<Result<Stored, R>, E>,
    read: impl AsyncFnOnce(Vec<String>) -> Result<Vec<(String, Vec<u8>)>, E>,
) -> Result<Result<Got, R>, E> {
    let approved = match ask(body).await? {
        Ok(approved) => approved,
        Err(reply) => return Ok(Err(reply)),
    };
    let asked = Want::from_bytes(body)?.hashes;
    let keys = approved.hashes.iter().map(|h| blob_key(org, h)).collect();
    let (held, found): (Vec<_>, Vec<_>) = read(keys)
        .await?
        .into_iter()
        .filter_map(|(key, bytes)| Some((hash_of_key(&key)?, Some(bytes))))
        .unzip();
    Ok(Ok(got(&asked, &held, found)))
}

/// Reads `AT_ONCE` objects together and asks for no more once one does not fit, so a reply holds
/// no more than the limit. `open` finds the objects of some keys, `size` is known before the bytes
/// are read, and `bytes` reads them.
pub async fn read_within<O, E>(
    keys: Vec<String>,
    mut open: impl AsyncFnMut(&[String]) -> Result<Vec<Option<O>>, E>,
    size: impl Fn(&O) -> u64,
    mut bytes: impl AsyncFnMut(O) -> Result<Option<Vec<u8>>, E>,
) -> Result<Vec<(String, Vec<u8>)>, E> {
    let (mut read, mut held) = (Vec::new(), 0);
    for some in keys.chunks(AT_ONCE) {
        let mut full = false;
        for (key, object) in some.iter().zip(open(some).await?) {
            let Some(object) = object else {
                continue;
            };
            if held + size(&object) > MOST_BLOB_BYTES as u64 {
                full = true;
                continue;
            }
            let Some(blob) = bytes(object).await? else {
                continue;
            };
            held += blob.len() as u64;
            read.push((key.clone(), blob));
        }
        if full {
            break;
        }
    }
    Ok(read)
}
