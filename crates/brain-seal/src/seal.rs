//! What an epoch key seals: files, the sealed part of a payload and the link back to the epoch
//! before. All three are a suite byte, the random bytes of this seal, a commitment to the key and
//! an XChaCha20-Poly1305 ciphertext with its tag.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use hpke::aead::ChaCha20Poly1305;
use hpke::kdf::HkdfSha256;
use hpke::kem::XWingRejectNonContrib as XWing;
use hpke::{
    Deserializable, HpkeError, Kem, OpModeR, OpModeS, Serializable, single_shot_open,
    single_shot_seal,
};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

use crate::keys::random;
use crate::{EpochKey, Error, Id, Result, WrapPublic, WrapSecret, pad, unpad};

const SUITE: u8 = 1;

const FILE: &[u8] = b"brain/v1/file";
const META: &[u8] = b"brain/v1/meta";
const BACK: &[u8] = b"brain/v1/back";
const COMMIT: &[u8] = b"brain/v1/commit";
const WRAP: &[u8] = b"brain/v1/wrap";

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

/// The place a back link belongs: the log and the new epoch. The epoch of the old key follows it
/// as the last field of the place, and is stored in the link.
#[derive(Debug, Clone, Copy)]
pub struct BackCtx {
    pub org: Id,
    pub log: Id,
    pub epoch: u32,
}

impl BackCtx {
    fn bytes(&self, from_epoch: u32) -> Vec<u8> {
        let (epoch, from_epoch) = (self.epoch.to_be_bytes(), from_epoch.to_be_bytes());
        [&self.org[..], &self.log, &epoch, &from_epoch].concat()
    }
}

/// What one seal is under, derived from the epoch key, the seal's random bytes and its place. The
/// HKDF info is the label, the suite byte and the place.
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
    hkdf.expand_multi_info(&[label, &[SUITE], place], &mut *out)
        .expect("56 bytes is a valid length");
    hkdf.expand_multi_info(&[COMMIT, label, &[SUITE], place], &mut commitment)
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

/// The suite, `front` (what a layout stores between the suite and the random bytes), the random
/// bytes and the commitment, then the ciphertext. `aad` is what the layout binds, and the
/// commitment is checked before anything is decrypted.
fn seal(
    derived: &Derived,
    nonce: &[u8; 24],
    front: &[u8],
    random: &[u8],
    aad: &[u8],
    plain: &[u8],
) -> Vec<u8> {
    let mut out = [&[SUITE][..], front, random, &derived.commitment].concat();
    out.extend(aead_seal(&derived.key, nonce, aad, plain));
    out
}

/// The parts of a sealed value: `P` bytes of front, `N` random bytes, the commitment and the rest.
struct Sealed<'a, const P: usize, const N: usize> {
    front: &'a [u8; P],
    random: &'a [u8; N],
    commitment: &'a [u8; 32],
    ciphertext: &'a [u8],
}

impl<'a, const P: usize, const N: usize> Sealed<'a, P, N> {
    fn parse(sealed: &'a [u8]) -> Result<Self> {
        let (&suite, rest) = sealed.split_first().ok_or(Error::Malformed)?;
        if suite != SUITE {
            return Err(Error::Suite);
        }
        let (front, rest) = rest.split_first_chunk().ok_or(Error::Malformed)?;
        let (random, rest) = rest.split_first_chunk().ok_or(Error::Malformed)?;
        let (commitment, ciphertext) = rest.split_first_chunk().ok_or(Error::Malformed)?;
        Ok(Sealed {
            front,
            random,
            commitment,
            ciphertext,
        })
    }

    /// Checks the commitment before anything is decrypted.
    fn open(&self, derived: &Derived, nonce: &[u8; 24], aad: &[u8]) -> Result<Vec<u8>> {
        if !bool::from(derived.commitment.ct_eq(self.commitment)) {
            return Err(Error::Commitment);
        }
        let sealed = Payload {
            msg: self.ciphertext,
            aad,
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
    seal_file_raw(epoch, ctx, file_nonce, &pad(plain))
}

/// Seals `padded` as it is, so a test can seal what `pad` never makes.
pub fn seal_file_raw(
    epoch: &EpochKey,
    ctx: &FileCtx,
    file_nonce: [u8; 32],
    padded: &[u8],
) -> Vec<u8> {
    let place = ctx.bytes();
    let derived = derive(epoch, &file_nonce, FILE, &place);
    let aad = [&[SUITE][..], &file_nonce, &place].concat();
    seal(&derived, &derived.nonce, &[], &file_nonce, &aad, padded)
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
    let sealed = Sealed::<0, 32>::parse(blob)?;
    let place = ctx.bytes();
    let derived = derive(epoch, sealed.random, FILE, &place);
    let aad = [&[SUITE][..], sealed.random, &place].concat();
    unpad(&sealed.open(&derived, &derived.nonce, &aad)?)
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
    seal_payload_raw(epoch, nonce, header, &pad(plain))
}

/// Seals `padded` as it is, so a test can seal what `pad` never makes. The stored random bytes are
/// the nonce.
pub fn seal_payload_raw(
    epoch: &EpochKey,
    nonce: [u8; 24],
    header: &[u8],
    padded: &[u8],
) -> Vec<u8> {
    let derived = derive(epoch, &nonce, META, header);
    let aad = [&[SUITE][..], &nonce, header].concat();
    seal(&derived, &nonce, &[], &nonce, &aad, padded)
}

pub fn open_payload(epoch: &EpochKey, header: &[u8], sealed: &[u8]) -> Result<Vec<u8>> {
    let sealed = Sealed::<0, 24>::parse(sealed)?;
    let derived = derive(epoch, sealed.random, META, header);
    let aad = [&[SUITE][..], sealed.random, header].concat();
    unpad(&sealed.open(&derived, sealed.random, &aad)?)
}

/// Seals `old`, the key of epoch `from_epoch`, under the new one, so a computer given `new` can
/// read back. The suite byte and the place are its associated data; the old key is not padded.
pub fn seal_back_link(new: &EpochKey, ctx: &BackCtx, from_epoch: u32, old: &EpochKey) -> Vec<u8> {
    seal_back_link_with(new, random(), ctx, from_epoch, &old.0)
}

pub fn seal_back_link_with(
    new: &EpochKey,
    nonce: [u8; 24],
    ctx: &BackCtx,
    from_epoch: u32,
    old: &[u8],
) -> Vec<u8> {
    let place = ctx.bytes(from_epoch);
    let derived = derive(new, &nonce, BACK, &place);
    let aad = [&[SUITE][..], &place].concat();
    let front = from_epoch.to_be_bytes();
    seal(&derived, &nonce, &front, &nonce, &aad, old)
}

/// The epoch of the old key and the key.
pub fn open_back_link(new: &EpochKey, ctx: &BackCtx, link: &[u8]) -> Result<(u32, EpochKey)> {
    let sealed = Sealed::<4, 24>::parse(link)?;
    let from_epoch = u32::from_be_bytes(*sealed.front);
    let place = ctx.bytes(from_epoch);
    let derived = derive(new, sealed.random, BACK, &place);
    let aad = [&[SUITE][..], &place].concat();
    let old = Zeroizing::new(sealed.open(&derived, sealed.random, &aad)?);
    Ok((from_epoch, EpochKey::try_from(old.as_slice())?))
}

/// The suite of a wrap: X-Wing, HKDF-SHA256 and ChaCha20-Poly1305, the only one there is.
const WRAP_SUITE: u8 = 1;

/// What a wrap is for. A wrap opens only for the kind it was made for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WrapKind {
    LogKey = 0,
    Challenge = 1,
    Reveal = 2,
    Welcome = 3,
}

/// The place a wrap belongs, bound into its HPKE info.
#[derive(Debug, Clone, Copy)]
pub struct WrapCtx {
    pub kind: WrapKind,
    pub org: Id,
    pub log: Id,
    pub epoch: u32,
}

impl WrapCtx {
    fn info(&self) -> Vec<u8> {
        let (suite, kind, epoch) = (WRAP_SUITE, self.kind as u8, self.epoch.to_be_bytes());
        [WRAP, &[suite, kind], &self.org, &self.log, &epoch].concat()
    }
}

/// `secret` sealed to one computer: the suite byte, X-Wing's encapsulated key and the ciphertext.
/// Nothing in it says who it is for.
pub fn wrap(to: &WrapPublic, ctx: &WrapCtx, secret: &[u8]) -> Result<Vec<u8>> {
    let to = <XWing as Kem>::PublicKey::from_bytes(&to.0[..]).map_err(|_| Error::Malformed)?;
    let (enc, sealed) = single_shot_seal::<ChaCha20Poly1305, HkdfSha256, XWing>(
        &OpModeS::Base,
        &to,
        &ctx.info(),
        secret,
        &[],
    )
    .expect("a valid key encapsulates");
    Ok([&[WRAP_SUITE][..], &enc.to_bytes(), &sealed].concat())
}

pub fn unwrap(secret: &WrapSecret, ctx: &WrapCtx, wrapped: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let (&suite, rest) = wrapped.split_first().ok_or(Error::Malformed)?;
    if suite != WRAP_SUITE {
        return Err(Error::Suite);
    }
    let (enc, sealed) = rest.split_first_chunk::<1120>().ok_or(Error::Malformed)?;
    open_hpke(secret, &ctx.info(), &[], enc, sealed).map(Zeroizing::new)
}

/// HPKE base mode with X-Wing that rejects a non-contributory X25519 part, HKDF-SHA256 and
/// ChaCha20-Poly1305: the one way anything is opened with a wrap key.
pub fn open_hpke(
    secret: &WrapSecret,
    info: &[u8],
    aad: &[u8],
    enc: &[u8],
    ciphertext: &[u8],
) -> Result<Vec<u8>> {
    let secret = <XWing as Kem>::PrivateKey::from_bytes(&secret.0).expect("32 bytes");
    let enc = <XWing as Kem>::EncappedKey::from_bytes(enc).map_err(|_| Error::Malformed)?;
    single_shot_open::<ChaCha20Poly1305, HkdfSha256, XWing>(
        &OpModeR::Base,
        &secret,
        &enc,
        info,
        ciphertext,
        aad,
    )
    .map_err(|e| match e {
        HpkeError::DecapError => Error::Decapsulation,
        _ => Error::Open,
    })
}
