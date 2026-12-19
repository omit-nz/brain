//! The owner set as the logs carry it: the twin of `brain-wire`'s `OwnerSet` with its own encoder,
//! pinned to the same vector since neither crate may depend on the other, the records and identity
//! signatures that let a folder log judge a set alone, and what voiding a stolen computer's epochs
//! is written in. Shapes only: who may sign what is the roster's to judge.

use ed25519_dalek::{Signer, SigningKey};
use sha2::{Digest, Sha256};

use crate::codec::{Canonical, Reader, Writer};
use crate::roster::Device;
use crate::{
    EpochKey, Error, Id, IdentityKey, IdentityPublic, IdentitySignature, Result, open_payload,
    seal_payload, verify_identity,
};

/// The domain of every signature over an owner set: an access key's, framed as `brain-wire`
/// frames it, and an identity's over the set and its records.
pub const OWNERS: &[u8] = b"brain owners v1";

/// The domain of an approval of a `Void`.
pub const VOID: &[u8] = b"brain void v1";

/// The whole owner set of a team, written as `brain-wire` writes its `OwnerSet`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnerSet {
    pub org: Id,
    pub number: u64,
    /// Each Admin access key and its owner, a hash of the person id keyed by the organisation.
    pub admins: Vec<([u8; 32], [u8; 32])>,
    /// The keys the set removes, named apart from those that only stop being Admin.
    pub removed: Vec<[u8; 32]>,
    pub recovery: [u8; 32],
}

impl Canonical for OwnerSet {
    fn write(&self, w: &mut Writer) {
        w.raw(&self.org).u64(self.number);
        w.u32(u32::try_from(self.admins.len()).expect("under 4 GiB"));
        self.admins.iter().for_each(|(key, owner)| {
            w.raw(key).raw(owner);
        });
        w.u32(u32::try_from(self.removed.len()).expect("under 4 GiB"));
        self.removed.iter().for_each(|key| {
            w.raw(key);
        });
        w.raw(&self.recovery);
    }

    fn read(r: &mut Reader) -> Result<Self> {
        Ok(OwnerSet {
            org: r.array()?,
            number: r.u64()?,
            admins: (0..r.count()?)
                .map(|_| Ok((r.array()?, r.array()?)))
                .collect::<Result<_>>()?,
            removed: (0..r.count()?).map(|_| r.array()).collect::<Result<_>>()?,
            recovery: r.array()?,
        })
    }
}

impl OwnerSet {
    /// The SHA-256 of the set's encoding: the hash a team entry and a folder entry name.
    pub fn hash(&self) -> [u8; 32] {
        Sha256::digest(self.to_bytes()).into()
    }

    /// What an access key signs for the relay: the domain as a u32 length and its bytes, the set,
    /// the epoch its records are sealed under and the SHA-256 of what is sealed.
    pub fn access_message(&self, sealed_epoch: u32, sealed_hash: &[u8; 32]) -> Vec<u8> {
        let mut w = Writer::default();
        w.bytes(OWNERS);
        self.write(&mut w);
        w.u32(sealed_epoch).raw(sealed_hash);
        w.into_bytes()
    }

    /// An access key's signature over this set, as the team object checks it.
    pub fn endorse(
        &self,
        access: &SigningKey,
        sealed_epoch: u32,
        sealed_hash: &[u8; 32],
    ) -> [u8; 64] {
        access
            .sign(&self.access_message(sealed_epoch, sealed_hash))
            .to_bytes()
    }
}

/// One identity's signature, naming the computer that made it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approval {
    pub by: Id,
    pub signature: IdentitySignature,
}

impl Canonical for Approval {
    fn write(&self, w: &mut Writer) {
        w.raw(&self.by);
        self.signature.write(w);
    }

    fn read(r: &mut Reader) -> Result<Self> {
        Ok(Approval {
            by: r.array()?,
            signature: Canonical::read(r)?,
        })
    }
}

/// An owner set with the full record of each computer it lists and of the kit, and the identity
/// signatures over the set and the records alone: two authorities', one for a proposal, or the
/// recovery key's alone for the one set after a release. A folder log and a partner judge a set
/// by this and nothing else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetEntry {
    pub set: OwnerSet,
    pub records: Vec<Device>,
    pub approvals: Vec<Approval>,
}

impl Canonical for SetEntry {
    fn write(&self, w: &mut Writer) {
        self.set.write(w);
        w.list(&self.records).list(&self.approvals);
    }

    fn read(r: &mut Reader) -> Result<Self> {
        Ok(SetEntry {
            set: Canonical::read(r)?,
            records: r.list()?,
            approvals: r.list()?,
        })
    }
}

impl SetEntry {
    /// What an identity signs under `OWNERS`: the set, then the records as a list.
    pub fn message(set: &OwnerSet, records: &[Device]) -> Vec<u8> {
        let mut w = Writer::default();
        set.write(&mut w);
        w.list(records);
        w.into_bytes()
    }

    /// `key`'s approval of `set` and `records`, made by computer `by`.
    pub fn approve(set: &OwnerSet, records: &[Device], by: Id, key: &IdentityKey) -> Approval {
        Approval {
            by,
            signature: key.sign(OWNERS, &Self::message(set, records)),
        }
    }

    /// Whether `approval` is `signer`'s over this set and these records.
    pub fn verify(&self, approval: &Approval, signer: &IdentityPublic) -> Result<()> {
        verify_identity(
            signer,
            OWNERS,
            &Self::message(&self.set, &self.records),
            &approval.signature,
        )
    }
}

/// What the relay stores of a set beside it, unread: the records and the identity signatures,
/// sealed with `seal_payload` under the team key of `sealed_epoch`, with the place `OWNERS` as a
/// u32 length and its bytes, the organisation, the set number and `sealed_epoch`.
pub fn seal_set(key: &EpochKey, entry: &SetEntry, sealed_epoch: u32) -> Vec<u8> {
    let mut plain = Writer::default();
    plain.list(&entry.records).list(&entry.approvals);
    seal_payload(
        key,
        &set_place(&entry.set, sealed_epoch),
        &plain.into_bytes(),
    )
}

/// The records and signatures sealed beside `set`, as a `SetEntry`.
pub fn open_set(
    key: &EpochKey,
    set: &OwnerSet,
    sealed_epoch: u32,
    sealed: &[u8],
) -> Result<SetEntry> {
    let plain = open_payload(key, &set_place(set, sealed_epoch), sealed)?;
    let (records, approvals) = Reader::read_all(&plain, |r| Ok((r.list()?, r.list()?)))?;
    Ok(SetEntry {
        set: set.clone(),
        records,
        approvals,
    })
}

fn set_place(set: &OwnerSet, sealed_epoch: u32) -> Vec<u8> {
    let mut w = Writer::default();
    w.bytes(OWNERS)
        .raw(&set.org)
        .u64(set.number)
        .u32(sealed_epoch);
    w.into_bytes()
}

/// A second owner's two signatures over a set, which reach the computer that sends them wrapped
/// to its wrap key in an `Approve`'s clear part (`WrapKind::Signatures`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoSigned {
    /// The access key and its signature, for the relay.
    pub key: [u8; 32],
    pub access: [u8; 64],
    /// The identity signature, for folder logs.
    pub approval: Approval,
}

impl Canonical for CoSigned {
    fn write(&self, w: &mut Writer) {
        w.raw(&self.key).raw(&self.access);
        self.approval.write(w);
    }

    fn read(r: &mut Reader) -> Result<Self> {
        Ok(CoSigned {
            key: r.array()?,
            access: r.array()?,
            approval: Canonical::read(r)?,
        })
    }
}

/// Voids what one computer's `NewEpoch`s made from `from_seq` on, under a new epoch. On a folder
/// log `sets` carries, in order, any set the log lacks; on a team log it is empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Void {
    pub device: Id,
    pub from_seq: u64,
    pub commitment: [u8; 32],
    /// Two authorities', or one by the current recovery key for a released kit.
    pub approvals: Vec<Approval>,
    pub sets: Vec<SetEntry>,
}

impl Canonical for Void {
    fn write(&self, w: &mut Writer) {
        w.raw(&self.device)
            .u64(self.from_seq)
            .raw(&self.commitment)
            .list(&self.approvals)
            .list(&self.sets);
    }

    fn read(r: &mut Reader) -> Result<Self> {
        Ok(Void {
            device: r.array()?,
            from_seq: r.u64()?,
            commitment: r.array()?,
            approvals: r.list()?,
            sets: r.list()?,
        })
    }
}

impl Void {
    /// What an approval signs under `VOID`: the organisation, the log, the device, `from_seq`,
    /// the new epoch and the commitment.
    pub fn message(org: Id, at: &VoidAt, device: Id) -> Vec<u8> {
        let mut w = Writer::default();
        w.raw(&org)
            .raw(&at.log)
            .raw(&device)
            .u64(at.from_seq)
            .u32(at.epoch)
            .raw(&at.commitment);
        w.into_bytes()
    }
}

/// One log a void request covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VoidAt {
    pub log: Id,
    pub from_seq: u64,
    pub epoch: u32,
    pub commitment: [u8; 32],
}

impl Canonical for VoidAt {
    fn write(&self, w: &mut Writer) {
        w.raw(&self.log)
            .u64(self.from_seq)
            .u32(self.epoch)
            .raw(&self.commitment);
    }

    fn read(r: &mut Reader) -> Result<Self> {
        Ok(VoidAt {
            log: r.array()?,
            from_seq: r.u64()?,
            epoch: r.u32()?,
            commitment: r.array()?,
        })
    }
}

/// What a voiding owner shows another as one string, outside the relay: each log to void, and the
/// owner set that cuts the computer, to be co-signed so the cut lands first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoidRequest {
    pub org: Id,
    pub device: Id,
    pub logs: Vec<VoidAt>,
    pub set: OwnerSet,
    pub sealed_epoch: u32,
    pub sealed_hash: [u8; 32],
}

impl Canonical for VoidRequest {
    fn write(&self, w: &mut Writer) {
        w.raw(&self.org).raw(&self.device).list(&self.logs);
        self.set.write(w);
        w.u32(self.sealed_epoch).raw(&self.sealed_hash);
    }

    fn read(r: &mut Reader) -> Result<Self> {
        Ok(VoidRequest {
            org: r.array()?,
            device: r.array()?,
            logs: r.list()?,
            set: Canonical::read(r)?,
            sealed_epoch: r.u32()?,
            sealed_hash: r.array()?,
        })
    }
}

/// The other owner's answer as one string: an approval of each log's void, in the request's
/// order, and both signatures over the set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoidApproval {
    pub by: Id,
    pub voids: Vec<IdentitySignature>,
    pub set: CoSigned,
}

impl Canonical for VoidApproval {
    fn write(&self, w: &mut Writer) {
        w.raw(&self.by).list(&self.voids);
        self.set.write(w);
    }

    fn read(r: &mut Reader) -> Result<Self> {
        Ok(VoidApproval {
            by: r.array()?,
            voids: r.list()?,
            set: Canonical::read(r)?,
        })
    }
}

const REQUEST_TEXT: &str = "brain-void-request-1-";
const APPROVAL_TEXT: &str = "brain-void-approval-1-";

impl VoidRequest {
    /// The request as one string: a prefix and the encoding in lowercase hex.
    pub fn to_text(&self) -> String {
        text(REQUEST_TEXT, &self.to_bytes())
    }

    /// The request from what was pasted, ignoring white space, or why it is not one.
    pub fn parse(pasted: &str) -> Result<VoidRequest> {
        VoidRequest::from_bytes(&untext(REQUEST_TEXT, pasted)?)
    }
}

impl VoidApproval {
    pub fn to_text(&self) -> String {
        text(APPROVAL_TEXT, &self.to_bytes())
    }

    pub fn parse(pasted: &str) -> Result<VoidApproval> {
        VoidApproval::from_bytes(&untext(APPROVAL_TEXT, pasted)?)
    }
}

fn text(prefix: &str, bytes: &[u8]) -> String {
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!("{prefix}{hex}")
}

fn untext(prefix: &str, pasted: &str) -> Result<Vec<u8>> {
    let joined: String = pasted.chars().filter(|c| !c.is_whitespace()).collect();
    let hex = joined.strip_prefix(prefix).ok_or(Error::Malformed)?;
    if hex.len() % 2 != 0 || !hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(Error::Malformed);
    }
    (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).map_err(|_| Error::Malformed))
        .collect()
}
