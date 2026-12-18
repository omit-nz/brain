//! Padmé padding with a floor, so a stored length says little about what is in it.

use crate::{Error, Result};

const FLOOR: u64 = 4096;

/// The length `n` bytes are stored as: Padmé, never under 4096. It covers `n` for every `n`: the
/// last lengths of u64, which Padmé would round past u64::MAX, stay at u64::MAX.
pub fn padded_len(n: u64) -> u64 {
    let n = n.max(FLOOR);
    let exponent = n.ilog2();
    let kept = exponent.ilog2() + 1;
    n.checked_next_multiple_of(1 << (exponent - kept))
        .unwrap_or(u64::MAX)
}

/// The length as a big endian u32, the bytes, then zeros up to `padded_len`. It panics on 4 GiB or
/// more, which no caller seals: a note is at most 1 MiB.
pub fn pad(plain: &[u8]) -> Vec<u8> {
    let len = u32::try_from(plain.len()).expect("under 4 GiB");
    let mut out = len.to_be_bytes().to_vec();
    out.extend_from_slice(plain);
    out.resize(padded_len(out.len() as u64) as usize, 0);
    out
}

/// The bytes `pad` was given. Any other spelling of them is refused.
pub fn unpad(padded: &[u8]) -> Result<Vec<u8>> {
    let (len, rest) = padded.split_first_chunk().ok_or(Error::Malformed)?;
    let len = u32::from_be_bytes(*len);
    // The stored length holds the bytes, so the split below cannot run past the end.
    if padded.len() as u64 != padded_len(4 + u64::from(len)) {
        return Err(Error::Malformed);
    }
    let (plain, zeros) = rest.split_at(len as usize);
    if zeros.iter().any(|&b| b != 0) {
        return Err(Error::Malformed);
    }
    Ok(plain.to_vec())
}
