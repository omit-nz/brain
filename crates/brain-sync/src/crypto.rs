//! A computer's keys, and the sealing every note and key travels under. Only published,
//! audited primitives: Ed25519, X25519, HKDF-SHA256 and XChaCha20-Poly1305.

use std::io;
use std::path::Path;

use brain_log::Key;
use brain_platform::fs::{Privacy, write_atomic};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use ed25519_dalek::SigningKey;
use hkdf::Hkdf;
use sha2::Sha256;
use x25519_dalek::{PublicKey, StaticSecret};

const KEY_FILE: &str = "computer.key";

pub fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).expect("the system has randomness");
    b
}

/// A computer's two keys: the one it signs with and the one a content key is wrapped to.
pub struct Computer {
    pub signing: SigningKey,
    pub wrapping: StaticSecret,
}

impl Computer {
    pub fn generate() -> Computer {
        Computer {
            signing: SigningKey::from_bytes(&random()),
            wrapping: StaticSecret::from(random::<32>()),
        }
    }

    pub fn signing_public(&self) -> Key {
        Key(self.signing.verifying_key().to_bytes())
    }

    pub fn wrapping_public(&self) -> PublicKey {
        PublicKey::from(&self.wrapping)
    }

    /// Owner-only, in the `sync` folder of `data`.
    pub fn save(&self, data: &Path) -> io::Result<()> {
        let mut bytes = self.signing.to_bytes().to_vec();
        bytes.extend_from_slice(&self.wrapping.to_bytes());
        write_atomic(
            data,
            &Path::new("sync").join(KEY_FILE),
            &bytes,
            Privacy::Private,
        )
    }

    pub fn load(data: &Path) -> io::Result<Option<Computer>> {
        let bytes = match std::fs::read(data.join("sync").join(KEY_FILE)) {
            Ok(b) => b,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let bytes: [u8; 64] = bytes.try_into().map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidData, "a key file of the wrong size")
        })?;
        let (s, w) = bytes.split_at(32);
        Ok(Some(Computer {
            signing: SigningKey::from_bytes(s.try_into().unwrap()),
            wrapping: StaticSecret::from(<[u8; 32]>::try_from(w).unwrap()),
        }))
    }
}

/// The key one epoch of a workspace is sealed under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpochKey(pub [u8; 32]);

/// What a sealed entry is bound to, so one moved to another place does not open.
#[derive(Debug, Clone)]
pub struct Aad {
    pub workspace: [u8; 16],
    pub epoch: u32,
    pub author: [u8; 32],
    pub seq: u64,
}

impl Aad {
    fn bytes(&self) -> Vec<u8> {
        let mut b = b"brain seal v1".to_vec();
        b.extend_from_slice(&self.workspace);
        b.extend_from_slice(&self.epoch.to_be_bytes());
        b.extend_from_slice(&self.author);
        b.extend_from_slice(&self.seq.to_be_bytes());
        b
    }
}

pub fn seal(key: &EpochKey, aad: &Aad, plain: &[u8]) -> ([u8; 24], Vec<u8>) {
    let nonce = random::<24>();
    let ct = XChaCha20Poly1305::new((&key.0).into())
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: plain,
                aad: &aad.bytes(),
            },
        )
        .expect("sealing cannot fail");
    (nonce, ct)
}

pub fn open(key: &EpochKey, aad: &Aad, nonce: &[u8; 24], ct: &[u8]) -> Option<Vec<u8>> {
    XChaCha20Poly1305::new((&key.0).into())
        .decrypt(
            XNonce::from_slice(nonce),
            Payload {
                msg: ct,
                aad: &aad.bytes(),
            },
        )
        .ok()
}

/// A content key wrapped to one computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wrapped(pub Vec<u8>);

fn box_key(shared: &[u8; 32], eph: &PublicKey, to: &PublicKey) -> [u8; 32] {
    let mut salt = eph.as_bytes().to_vec();
    salt.extend_from_slice(to.as_bytes());
    let mut k = [0u8; 32];
    Hkdf::<Sha256>::new(Some(&salt), shared)
        .expand(b"brain sync v1 wrap", &mut k)
        .expect("32 bytes is a valid length");
    k
}

/// `plain` sealed so only the holder of `to`'s secret opens it: an ephemeral X25519 key, HKDF,
/// then XChaCha20-Poly1305 with `ctx` bound in. The same construction wraps a content key and
/// seals a join's reveal.
pub fn seal_to(to: &PublicKey, ctx: &[u8], plain: &[u8]) -> Vec<u8> {
    let eph = StaticSecret::from(random::<32>());
    let eph_pub = PublicKey::from(&eph);
    let key = box_key(eph.diffie_hellman(to).as_bytes(), &eph_pub, to);
    let nonce = random::<24>();
    let ct = XChaCha20Poly1305::new((&key).into())
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: plain,
                aad: ctx,
            },
        )
        .expect("sealing cannot fail");
    let mut out = eph_pub.as_bytes().to_vec();
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    out
}

pub fn open_from(sealed: &[u8], secret: &StaticSecret, ctx: &[u8]) -> Option<Vec<u8>> {
    if sealed.len() < 56 {
        return None;
    }
    let eph = PublicKey::from(<[u8; 32]>::try_from(&sealed[..32]).ok()?);
    let nonce = &sealed[32..56];
    let me = PublicKey::from(secret);
    let key = box_key(secret.diffie_hellman(&eph).as_bytes(), &eph, &me);
    XChaCha20Poly1305::new((&key).into())
        .decrypt(
            XNonce::from_slice(nonce),
            Payload {
                msg: &sealed[56..],
                aad: ctx,
            },
        )
        .ok()
}

pub fn wrap(key: &EpochKey, to: &PublicKey, ctx: &[u8]) -> Wrapped {
    Wrapped(seal_to(to, ctx, &key.0))
}

pub fn unwrap(w: &Wrapped, secret: &StaticSecret, ctx: &[u8]) -> Option<EpochKey> {
    open_from(&w.0, secret, ctx)?.try_into().ok().map(EpochKey)
}
