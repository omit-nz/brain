//! The owner set of a team: which access keys are Admin and whose they are, which it removes, and
//! the recovery key. Only the team object judges one, by its two access signatures; what it says
//! of people is sealed and opaque here. `brain-seal` keeps a twin of `OwnerSet` with its own
//! encoder, pinned to the same vector.

use ed25519_dalek::{Signer, SigningKey};
use sha2::{Digest, Sha256};

use crate::{Id, Refused, Wire};

/// The domain of an owner set's access signatures.
pub const OWNERS: &[u8] = b"brain owners v1";

record! {
    /// The whole set, never a change to it. `admins` is each Admin access key with its owner, a
    /// hash of the person id keyed by the organisation, so all of one owner's computers count as
    /// one authority. `removed` names apart the keys the set removes from those that only stop
    /// being Admin.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct OwnerSet {
        pub org: Id,
        pub number: u64,
        pub admins: Vec<([u8; 32], [u8; 32])>,
        pub removed: Vec<[u8; 32]>,
        pub recovery: [u8; 32],
    }
}

impl OwnerSet {
    /// The SHA-256 of the set's encoding, which the team entry that carries it names.
    pub fn hash(&self) -> [u8; 32] {
        Sha256::digest(self.to_bytes()).into()
    }

    /// What an access signature covers: the domain, the set, the epoch its records are sealed
    /// under and the SHA-256 of what is sealed.
    pub fn signed_bytes(&self, sealed_epoch: u32, sealed_hash: &[u8; 32]) -> Vec<u8> {
        let mut out = Vec::new();
        OWNERS.to_vec().put(&mut out);
        self.put(&mut out);
        sealed_epoch.put(&mut out);
        sealed_hash.put(&mut out);
        out
    }
}

record! {
    /// One access key's signature over a set.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Endorsement {
        pub key: [u8; 32],
        pub signature: [u8; 64],
    }
}

record! {
    /// A set as the relay takes it. `sealed` is the records and identity signatures sealed under
    /// the team key of `sealed_epoch`, stored and served unread. `by` holds two signatures by two
    /// authorities, or the recovery key's alone for the one set after a release.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Endorsed {
        pub set: OwnerSet,
        pub sealed_epoch: u32,
        pub sealed: Vec<u8>,
        pub by: Vec<Endorsement>,
    }
}

impl Endorsed {
    fn signed_bytes(&self) -> Vec<u8> {
        let sealed_hash: [u8; 32] = Sha256::digest(&self.sealed).into();
        self.set.signed_bytes(self.sealed_epoch, &sealed_hash)
    }

    /// `key`'s signature over this set, its sealed epoch and what is sealed.
    pub fn endorse(&self, key: &SigningKey) -> Endorsement {
        Endorsement {
            key: key.verifying_key().to_bytes(),
            signature: key.sign(&self.signed_bytes()).to_bytes(),
        }
    }

    /// Whether `endorsement` signs this set. Who may sign, and how many, is the team object's
    /// to judge.
    pub fn verify(&self, endorsement: &Endorsement) -> Result<(), Refused> {
        crate::verify_raw(
            &endorsement.key,
            &self.signed_bytes(),
            &endorsement.signature,
        )
    }
}

record! {
    /// Sets in number order: what the team object pushes to a folder object, through the outbox,
    /// and what it answers one that asks.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Sets {
        pub sets: Vec<Endorsed>,
    }
}

record! {
    /// A folder object asking the team object for every set from `from` on.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct WantSets {
        pub from: u64,
    }
}
