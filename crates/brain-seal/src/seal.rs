//! What an epoch key seals: files, the sealed part of a payload and the link back to the epoch
//! before. All three are a suite byte, the random bytes of this seal, a commitment to the key and
//! an XChaCha20-Poly1305 ciphertext with its tag.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

use crate::keys::random;
use crate::{EpochKey, Error, Id, Result, pad, unpad};

const SUITE: u8 = 1;

const FILE: &[u8] = b"brain/v1/file";
const META: &[u8] = b"brain/v1/meta";
const BACK: &[u8] = b"brain/v1/back";
const COMMIT: &[u8] = b"brain/v1/commit";

/// The place a file blob belongs. None of it is stored in the blob.
#[derive(Debug, Clone, Copy)]
pub struct FileCtx {
    pub org: Id,
    pub log: Id,
    pub epoch: u32,
    pub file_id: Id,
}

impl FileCtx {
    fn bytes(&self) -> Vec<u8> {
        let epoch = self.epoch.to_be_bytes();
        [&self.org[..], &self.log, &epoch, &self.file_id].concat()
    }
}

/// The place a back link belongs: the log and the new epoch.
#[derive(Debug, Clone, Copy)]
pub struct BackCtx {
    pub org: Id,
    pub log: Id,
    pub epoch: u32,
}

impl BackCtx {
    fn bytes(&self) -> Vec<u8> {
        [&self.org[..], &self.log, &self.epoch.to_be_bytes()].concat()
    }
}

/// What one seal is under, derived from the epoch key, the seal's random bytes and its place.
struct Derived {
    key: Zeroizing<[u8; 32]>,
    /// A file's nonce. A payload and a back link use their stored random bytes instead.
    nonce: [u8; 24],
    commitment: [u8; 32],
}

fn derive(epoch: &EpochKey, salt: &[u8], label: &[u8], place: &[u8]) -> Derived {
    let hkdf = Hkdf::<Sha256>::new(Some(salt), &epoch.0);
    let mut out = Zeroizing::new([0u8; 56]);
    let mut commitment = [0u8; 32];
    hkdf.expand_multi_info(&[label, place], &mut *out)
        .expect("56 bytes is a valid length");
    hkdf.expand_multi_info(&[COMMIT, label, place], &mut commitment)
        .expect("32 bytes is a valid length");
    let (key, nonce) = out.split_at(32);
    Derived {
        key: Zeroizing::new(key.try_into().expect("32 bytes")),
        nonce: nonce.try_into().expect("24 bytes"),
        commitment,
    }
}

/// XChaCha20-Poly1305, the one AEAD everything here is sealed with.
pub fn aead_seal(key: &[u8; 32], nonce: &[u8; 24], aad: &[u8], plain: &[u8]) -> Vec<u8> {
    XChaCha20Poly1305::new(key.into())
        .encrypt(&XNonce::from(*nonce), Payload { msg: plain, aad })
        .expect("sealing cannot fail")
}

/// The suite, the random bytes and the commitment, then the ciphertext. All three and the place
/// are associated data.
fn seal(derived: &Derived, nonce: &[u8; 24], random: &[u8], place: &[u8], plain: &[u8]) -> Vec<u8> {
    let mut out = [&[SUITE][..], random, &derived.commitment].concat();
    let aad = [&out[..], place].concat();
    out.extend(aead_seal(&derived.key, nonce, &aad, plain));
    out
}

/// The parts of a sealed value whose random part is `N` bytes.
struct Sealed<'a, const N: usize> {
    random: &'a [u8; N],
    commitment: &'a [u8; 32],
    front: &'a [u8],
    ciphertext: &'a [u8],
}

impl<'a, const N: usize> Sealed<'a, N> {
    fn parse(sealed: &'a [u8]) -> Result<Self> {
        let (&suite, rest) = sealed.split_first().ok_or(Error::Malformed)?;
        if suite != SUITE {
            return Err(Error::Suite);
        }
        let (random, rest) = rest.split_first_chunk().ok_or(Error::Malformed)?;
        let (commitment, ciphertext) = rest.split_first_chunk().ok_or(Error::Malformed)?;
        Ok(Sealed {
            random,
            commitment,
            front: &sealed[..sealed.len() - ciphertext.len()],
            ciphertext,
        })
    }

    /// Checks the commitment before anything is decrypted.
    fn open(&self, derived: &Derived, nonce: &[u8; 24], place: &[u8]) -> Result<Vec<u8>> {
        if !bool::from(derived.commitment.ct_eq(self.commitment)) {
            return Err(Error::Commitment);
        }
        let aad = [self.front, place].concat();
        let sealed = Payload {
            msg: self.ciphertext,
            aad: &aad,
        };
        XChaCha20Poly1305::new((&*derived.key).into())
            .decrypt(&XNonce::from(*nonce), sealed)
            .map_err(|_| Error::Open)
    }
}

pub fn seal_file(epoch: &EpochKey, ctx: &FileCtx, plain: &[u8]) -> Vec<u8> {
    seal_file_with(epoch, ctx, random(), plain)
}

pub fn seal_file_with(
    epoch: &EpochKey,
    ctx: &FileCtx,
    file_nonce: [u8; 32],
    plain: &[u8],
) -> Vec<u8> {
    let place = ctx.bytes();
    let derived = derive(epoch, &file_nonce, FILE, &place);
    seal(&derived, &derived.nonce, &file_nonce, &place, &pad(plain))
}

/// Opens a blob whose SHA-256 is `expected`, the hash the signed payload names.
pub fn open_file(
    epoch: &EpochKey,
    ctx: &FileCtx,
    blob: &[u8],
    expected: [u8; 32],
) -> Result<Vec<u8>> {
    if <[u8; 32]>::from(Sha256::digest(blob)) != expected {
        return Err(Error::Hash);
    }
    let sealed = Sealed::<32>::parse(blob)?;
    let place = ctx.bytes();
    let derived = derive(epoch, sealed.random, FILE, &place);
    unpad(&sealed.open(&derived, &derived.nonce, &place)?)
}

/// A payload or a back link: the stored random bytes are its nonce.
fn seal_with_nonce(
    epoch: &EpochKey,
    nonce: [u8; 24],
    label: &[u8],
    place: &[u8],
    plain: &[u8],
) -> Vec<u8> {
    let derived = derive(epoch, &nonce, label, place);
    seal(&derived, &nonce, &nonce, place, plain)
}

fn open_with_nonce(epoch: &EpochKey, label: &[u8], place: &[u8], bytes: &[u8]) -> Result<Vec<u8>> {
    let sealed = Sealed::<24>::parse(bytes)?;
    let derived = derive(epoch, sealed.random, label, place);
    sealed.open(&derived, sealed.random, place)
}

/// Seals the padded `plain` to the entry whose header bytes are `header`.
pub fn seal_payload(epoch: &EpochKey, header: &[u8], plain: &[u8]) -> Vec<u8> {
    seal_payload_with(epoch, random(), header, plain)
}

pub fn seal_payload_with(
    epoch: &EpochKey,
    nonce: [u8; 24],
    header: &[u8],
    plain: &[u8],
) -> Vec<u8> {
    seal_with_nonce(epoch, nonce, META, header, &pad(plain))
}

pub fn open_payload(epoch: &EpochKey, header: &[u8], sealed: &[u8]) -> Result<Vec<u8>> {
    unpad(&open_with_nonce(epoch, META, header, sealed)?)
}

/// Seals the previous epoch's key under the new one, so a computer given `new` can read back.
pub fn seal_back_link(new: &EpochKey, ctx: &BackCtx, old: &EpochKey) -> Vec<u8> {
    seal_back_link_with(new, random(), ctx, &old.0)
}

pub fn seal_back_link_with(new: &EpochKey, nonce: [u8; 24], ctx: &BackCtx, old: &[u8]) -> Vec<u8> {
    seal_with_nonce(new, nonce, BACK, &ctx.bytes(), old)
}

pub fn open_back_link(new: &EpochKey, ctx: &BackCtx, sealed: &[u8]) -> Result<EpochKey> {
    let old = Zeroizing::new(open_with_nonce(new, BACK, &ctx.bytes(), sealed)?);
    let old = old.as_slice().try_into().map_err(|_| Error::Malformed)?;
    Ok(EpochKey(old))
}
