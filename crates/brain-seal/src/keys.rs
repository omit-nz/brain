//! The keys. None prints and each is zeroed when dropped.

use std::fmt;

use ed25519_dalek::{Signer, SigningKey, VerifyingKey};
use getrandom::SysRng;
use hkdf::Hkdf;
use hpke::kem::XWingRejectNonContrib as XWing;
use hpke::{Deserializable, Kem, Serializable};
use ml_dsa::{
    EncodedSignature, EncodedVerifyingKey, Keypair, MlDsa65, Signature as MlDsaSignature,
    VerifyingKey as MlDsaVerifyingKey,
};
use sha2::{Digest, Sha256};

use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::{Error, Id, Result};

/// The key one epoch of a log is sealed under.
#[derive(Zeroize, ZeroizeOnDrop)]
pub struct EpochKey(pub(crate) [u8; 32]);

impl EpochKey {
    pub fn random() -> EpochKey {
        EpochKey(random())
    }

    /// For a wrap to another computer: the key leaves `brain-seal` only as a wrap.
    pub fn to_bytes(&self) -> Zeroizing<[u8; 32]> {
        Zeroizing::new(self.0)
    }

    /// A key that arrived as a wrap.
    pub fn from_bytes(bytes: &[u8; 32]) -> EpochKey {
        EpochKey(*bytes)
    }
}

/// What an unwrapped key is: a slice of exactly 32 bytes.
impl TryFrom<&[u8]> for EpochKey {
    type Error = Error;

    fn try_from(bytes: &[u8]) -> Result<EpochKey> {
        Ok(EpochKey(bytes.try_into().map_err(|_| Error::Malformed)?))
    }
}

impl fmt::Debug for EpochKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("EpochKey(..)")
    }
}

pub(crate) fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).expect("the system has randomness");
    bytes
}

fn hkdf32(seed: &[u8; 32], org: Id, info: &[u8]) -> Zeroizing<[u8; 32]> {
    let mut out = Zeroizing::new([0u8; 32]);
    Hkdf::<Sha256>::new(Some(&org), seed)
        .expand(info, &mut *out)
        .expect("32 bytes is a valid length");
    out
}

/// The seed of one side of one join request. An approver keeps one for the request, from which its
/// reply key and its number are made again after a restart; a joiner takes its one use reply key
/// from another. It is not a `DeviceSeed`, and no label of one is shared.
#[derive(Zeroize, ZeroizeOnDrop)]
pub struct JoinSeed([u8; 32]);

impl JoinSeed {
    pub fn random() -> JoinSeed {
        JoinSeed(random())
    }

    pub fn from_bytes(bytes: &[u8; 32]) -> JoinSeed {
        JoinSeed(*bytes)
    }

    /// For the secret store.
    pub fn to_bytes(&self) -> Zeroizing<[u8; 32]> {
        Zeroizing::new(self.0)
    }

    /// The one use X-Wing pair the other side seals to.
    pub fn reply_key(&self, org: Id) -> (WrapSecret, WrapPublic) {
        wrap_pair(&hkdf32(&self.0, org, b"brain/v1/join/reply"))
    }

    pub(crate) fn number(&self, org: Id, log: Id, request: u64) -> Zeroizing<[u8; 32]> {
        let info = [&b"brain/v1/join/number"[..], &log, &request.to_be_bytes()].concat();
        hkdf32(&self.0, org, &info)
    }
}

impl fmt::Debug for JoinSeed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("JoinSeed(..)")
    }
}

/// The one secret a computer keeps. Every key of its own is derived from it and an organisation.
#[derive(Zeroize, ZeroizeOnDrop)]
pub struct DeviceSeed([u8; 32]);

impl DeviceSeed {
    pub fn random() -> DeviceSeed {
        DeviceSeed(random())
    }

    pub fn from_bytes(bytes: &[u8; 32]) -> DeviceSeed {
        DeviceSeed(*bytes)
    }

    /// For the secret store and the recovery kit.
    pub fn to_bytes(&self) -> Zeroizing<[u8; 32]> {
        Zeroizing::new(self.0)
    }

    /// The first 32 bytes of HKDF-SHA256 over the seed, with the organisation as its salt.
    fn derive(&self, org: Id, info: &[u8]) -> Zeroizing<[u8; 32]> {
        hkdf32(&self.0, org, info)
    }

    pub fn identity(&self, org: Id) -> IdentityKey {
        let ed25519 = self.derive(org, b"brain/v1/identity/ed25519");
        let ml_dsa = self.derive(org, b"brain/v1/identity/ml-dsa");
        IdentityKey {
            ed25519: SigningKey::from_bytes(&ed25519),
            // A reference into the derived bytes, so the seed has no unzeroed copy on the stack.
            ml_dsa: ml_dsa::SigningKey::from_seed((&*ml_dsa).into()),
        }
    }

    /// The X-Wing key pair other computers wrap this computer's keys to.
    pub fn wrap_key(&self, org: Id) -> (WrapSecret, WrapPublic) {
        wrap_pair(&self.derive(org, b"brain/v1/wrap-key"))
    }

    /// The key a computer signs relay requests with, apart from its identity.
    pub fn access(&self, org: Id) -> SigningKey {
        SigningKey::from_bytes(&self.derive(org, b"brain/v1/access"))
    }
}

impl fmt::Debug for DeviceSeed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DeviceSeed(..)")
    }
}

/// The suite of an identity signature, the only one there is.
const SUITE: u8 = 1;

/// A computer's identity in one organisation: an Ed25519 key and an ML-DSA-65 key.
#[derive(ZeroizeOnDrop)]
pub struct IdentityKey {
    ed25519: SigningKey,
    ml_dsa: ml_dsa::SigningKey<MlDsa65>,
}

impl IdentityKey {
    pub fn public(&self) -> IdentityPublic {
        let mut ml_dsa = Box::new([0u8; 1952]);
        ml_dsa.copy_from_slice(&self.ml_dsa.verifying_key().encode());
        IdentityPublic {
            ed25519: self.ed25519.verifying_key().to_bytes(),
            ml_dsa,
        }
    }

    /// Both halves sign `msg` under `domain`, the string that says what kind of thing it is.
    pub fn sign(&self, domain: &'static [u8], msg: &[u8]) -> IdentitySignature {
        let ml_dsa = self
            .ml_dsa
            .expanded_key()
            .sign_randomized(msg, domain, &mut SysRng)
            .expect("a domain is under 256 bytes and the system has randomness");
        let mut ml = Box::new([0u8; 3309]);
        ml.copy_from_slice(&ml_dsa.encode());
        IdentitySignature {
            suite: SUITE,
            ed25519: self
                .ed25519
                .sign(&Zeroizing::new(framed(domain, msg)))
                .to_bytes(),
            ml_dsa: ml,
        }
    }
}

impl fmt::Debug for IdentityKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("IdentityKey(..)")
    }
}

/// The domain's length, the domain and the message: what Ed25519 signs, and what every hash of a
/// join or a kit is made over.
pub(crate) fn framed(domain: &[u8], msg: &[u8]) -> Vec<u8> {
    let len = u8::try_from(domain.len()).expect("a domain is under 256 bytes");
    [&[len][..], domain, msg].concat()
}

/// The public half of an identity: 32 bytes of Ed25519 and 1952 of ML-DSA-65, in that order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentityPublic {
    pub ed25519: [u8; 32],
    pub ml_dsa: Box<[u8; 1952]>,
}

impl IdentityPublic {
    pub fn to_bytes(&self) -> Vec<u8> {
        [&self.ed25519[..], &self.ml_dsa[..]].concat()
    }

    /// The SHA-256 of the 1984 bytes of `to_bytes` and of nothing else: the one hash that names an
    /// identity wherever a 32 byte field says "the hash of an identity".
    pub fn hash(&self) -> [u8; 32] {
        Sha256::digest(self.to_bytes()).into()
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<IdentityPublic> {
        let (ed25519, ml_dsa) = bytes.split_first_chunk().ok_or(Error::Malformed)?;
        Ok(IdentityPublic {
            ed25519: *ed25519,
            ml_dsa: Box::new(*<&[u8; 1952]>::try_from(ml_dsa).map_err(|_| Error::Malformed)?),
        })
    }
}

/// Two signatures over one message: a suite byte, 64 bytes of Ed25519, 3309 of ML-DSA-65.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentitySignature {
    pub suite: u8,
    pub ed25519: [u8; 64],
    pub ml_dsa: Box<[u8; 3309]>,
}

impl IdentitySignature {
    pub fn to_bytes(&self) -> Vec<u8> {
        [&[self.suite][..], &self.ed25519, &self.ml_dsa[..]].concat()
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<IdentitySignature> {
        let (&suite, rest) = bytes.split_first().ok_or(Error::Malformed)?;
        let (ed25519, ml_dsa) = rest.split_first_chunk().ok_or(Error::Malformed)?;
        let ml_dsa = <&[u8; 3309]>::try_from(ml_dsa).map_err(|_| Error::Malformed)?;
        if suite != SUITE {
            return Err(Error::Suite);
        }
        Ok(IdentitySignature {
            suite,
            ed25519: *ed25519,
            ml_dsa: Box::new(*ml_dsa),
        })
    }
}

/// Holds only if both halves verify. Ed25519 is verified strictly.
pub fn verify_identity(
    public: &IdentityPublic,
    domain: &'static [u8],
    msg: &[u8],
    signature: &IdentitySignature,
) -> Result<()> {
    if signature.suite != SUITE {
        return Err(Error::Suite);
    }
    VerifyingKey::from_bytes(&public.ed25519)
        .and_then(|key| {
            key.verify_strict(
                &Zeroizing::new(framed(domain, msg)),
                &ed25519_dalek::Signature::from_bytes(&signature.ed25519),
            )
        })
        .map_err(|_| Error::Signature)?;
    verify_ml_dsa(&public.ml_dsa, domain, msg, &signature.ml_dsa)
}

/// FIPS 204 `ML-DSA.Verify`, with `domain` as the context string.
pub fn verify_ml_dsa(
    public: &[u8; 1952],
    domain: &[u8],
    msg: &[u8],
    signature: &[u8; 3309],
) -> Result<()> {
    let public = EncodedVerifyingKey::<MlDsa65>::try_from(&public[..]).expect("1952 bytes");
    let signature = EncodedSignature::<MlDsa65>::try_from(&signature[..]).expect("3309 bytes");
    let public = MlDsaVerifyingKey::<MlDsa65>::decode(&public);
    let signature = MlDsaSignature::<MlDsa65>::decode(&signature).ok_or(Error::Signature)?;
    if !public.verify_with_context(msg, domain, &signature) {
        return Err(Error::Signature);
    }
    Ok(())
}

/// The X-Wing decapsulation key of a computer: its 32 byte seed.
#[derive(Zeroize, ZeroizeOnDrop)]
pub struct WrapSecret(pub(crate) [u8; 32]);

impl fmt::Debug for WrapSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("WrapSecret(..)")
    }
}

/// The X-Wing encapsulation key of a computer, 1216 bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrapPublic(pub Box<[u8; 1216]>);

/// The key pair of an X-Wing seed, as FIPS 203 and the X-Wing draft expand it.
pub fn wrap_pair(seed: &[u8; 32]) -> (WrapSecret, WrapPublic) {
    let secret = <XWing as Kem>::PrivateKey::from_bytes(seed).expect("32 bytes");
    let public = XWing::sk_to_pk(&secret).to_bytes();
    let public = WrapPublic(Box::new(public.as_slice().try_into().expect("1216 bytes")));
    (WrapSecret(*seed), public)
}
