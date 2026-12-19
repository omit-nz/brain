//! What a control entry says: the operations of a team log and of a folder log, with the one
//! encoding each is signed in.

use crate::codec::{Canonical, Reader, Writer};
use crate::owners::{SetEntry, Void};
use crate::{Error, Id, IdentityPublic, Result, WrapPublic};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Owner,
    Member,
}

/// What a log's state lets a computer do. `brain-sync` maps it to the wire `Right`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    Read,
    Write,
    Admin,
    Recover,
    Removed { until_seq: u64 },
}

/// Whether a brain hook or `capture` recorded a write, or nothing did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActorKind {
    Agent,
    Unrecorded,
}

/// A computer in the team log: the keys other computers need to read what it signs and to wrap
/// keys to it, and the access key the relay lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub id: Id,
    pub computer: String,
    pub identity: IdentityPublic,
    pub wrap: WrapPublic,
    pub access: [u8; 32],
}

/// A computer in a folder log, with what it may do there and until when (the relay's clock).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub device: Id,
    pub computer: String,
    pub identity: IdentityPublic,
    pub wrap: WrapPublic,
    pub access: [u8; 32],
    pub right: Held,
    pub not_after: Option<u64>,
}

/// A change to a team with two or more owners, which does nothing until a second owner approves it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Proposable {
    AddDevice {
        person: Id,
        name: String,
        device: Device,
    },
    RemoveDevice {
        device: Id,
    },
    SetRole {
        person: Id,
        role: Role,
    },
    ReplaceRecovery {
        device: Device,
    },
}

/// No variant holds a `TeamOp`, so decoding one never recurses. Every owner set has a team entry
/// that carries it with its records and identity signatures: the genesis for the first, then an
/// `Approve`, a `Confirm` or a `Veto`, and `Released` names the one a released kit signs alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TeamOp {
    Genesis {
        person: Id,
        name: String,
        recovery: Device,
        first: Device,
        /// The first owner set: the first computer and the kit.
        owners: SetEntry,
    },
    Change(Proposable),
    Propose {
        ops: Vec<Proposable>,
        /// The set its ops make, with the proposer's approval, where they change the owners.
        set: Option<SetEntry>,
    },
    Approve {
        proposals: Vec<[u8; 32]>,
        set: Option<SetEntry>,
    },
    Withdraw {
        proposals: Vec<[u8; 32]>,
    },
    NewEpoch {
        epoch: u32,
        /// `epoch_commitment` of the new key.
        commitment: [u8; 32],
    },
    Confirm {
        device: Id,
        set: Option<SetEntry>,
    },
    /// Two authorities stop a recovery, with a set that names a new recovery key.
    Veto {
        set: SetEntry,
    },
    /// The kit, after a recovery's wait, names the set it signs alone.
    Released {
        number: u64,
        hash: [u8; 32],
    },
    Void(Void),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderOp {
    /// `owners` is the team's set when the folder is made, with the full record of each owner
    /// computer and of the kit.
    Create {
        name: String,
        members: Vec<Member>,
        owners: SetEntry,
    },
    Grant {
        member: Member,
    },
    Revoke {
        device: Id,
    },
    NewEpoch {
        epoch: u32,
        commitment: [u8; 32],
    },
    /// The folder's set entry: a later owner set, which the owner pass writes.
    Owners(SetEntry),
    Void(Void),
}

/// The operation of a team log or of a folder log, so one cannot be read as the other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    Team(TeamOp),
    Folder(FolderOp),
}

impl Canonical for Role {
    fn write(&self, w: &mut Writer) {
        w.u8(*self as u8);
    }

    fn read(r: &mut Reader) -> Result<Self> {
        match r.u8()? {
            0 => Ok(Role::Owner),
            1 => Ok(Role::Member),
            _ => Err(Error::Malformed),
        }
    }
}

impl Canonical for ActorKind {
    fn write(&self, w: &mut Writer) {
        w.u8(*self as u8);
    }

    fn read(r: &mut Reader) -> Result<Self> {
        match r.u8()? {
            0 => Ok(ActorKind::Agent),
            1 => Ok(ActorKind::Unrecorded),
            _ => Err(Error::Malformed),
        }
    }
}

impl Canonical for Held {
    fn write(&self, w: &mut Writer) {
        match self {
            Held::Read => w.u8(0),
            Held::Write => w.u8(1),
            Held::Admin => w.u8(2),
            Held::Recover => w.u8(3),
            Held::Removed { until_seq } => w.u8(4).u64(*until_seq),
        };
    }

    fn read(r: &mut Reader) -> Result<Self> {
        Ok(match r.u8()? {
            0 => Held::Read,
            1 => Held::Write,
            2 => Held::Admin,
            3 => Held::Recover,
            4 => Held::Removed {
                until_seq: r.u64()?,
            },
            _ => return Err(Error::Malformed),
        })
    }
}

impl Canonical for Device {
    fn write(&self, w: &mut Writer) {
        w.raw(&self.id).bytes(self.computer.as_bytes());
        self.identity.write(w);
        self.wrap.write(w);
        w.raw(&self.access);
    }

    fn read(r: &mut Reader) -> Result<Self> {
        Ok(Device {
            id: r.array()?,
            computer: r.string()?,
            identity: Canonical::read(r)?,
            wrap: Canonical::read(r)?,
            access: r.array()?,
        })
    }
}

impl Canonical for Member {
    fn write(&self, w: &mut Writer) {
        w.raw(&self.device).bytes(self.computer.as_bytes());
        self.identity.write(w);
        self.wrap.write(w);
        w.raw(&self.access);
        self.right.write(w);
        w.option(self.not_after.as_ref(), |w, at| {
            w.u64(*at);
        });
    }

    fn read(r: &mut Reader) -> Result<Self> {
        Ok(Member {
            device: r.array()?,
            computer: r.string()?,
            identity: Canonical::read(r)?,
            wrap: Canonical::read(r)?,
            access: r.array()?,
            right: Canonical::read(r)?,
            not_after: r.option(Reader::u64)?,
        })
    }
}

impl Canonical for Proposable {
    fn write(&self, w: &mut Writer) {
        match self {
            Proposable::AddDevice {
                person,
                name,
                device,
            } => {
                w.u8(0).raw(person).bytes(name.as_bytes());
                device.write(w);
            }
            Proposable::RemoveDevice { device } => {
                w.u8(1).raw(device);
            }
            Proposable::SetRole { person, role } => {
                w.u8(2).raw(person);
                role.write(w);
            }
            Proposable::ReplaceRecovery { device } => {
                w.u8(3);
                device.write(w);
            }
        }
    }

    fn read(r: &mut Reader) -> Result<Self> {
        Ok(match r.u8()? {
            0 => Proposable::AddDevice {
                person: r.array()?,
                name: r.string()?,
                device: Canonical::read(r)?,
            },
            1 => Proposable::RemoveDevice { device: r.array()? },
            2 => Proposable::SetRole {
                person: r.array()?,
                role: Canonical::read(r)?,
            },
            3 => Proposable::ReplaceRecovery {
                device: Canonical::read(r)?,
            },
            _ => return Err(Error::Malformed),
        })
    }
}

fn hashes(r: &mut Reader) -> Result<Vec<[u8; 32]>> {
    (0..r.count()?).map(|_| r.array()).collect()
}

fn write_hashes(w: &mut Writer, hashes: &[[u8; 32]]) {
    w.u32(u32::try_from(hashes.len()).expect("under 4 GiB"));
    hashes.iter().for_each(|hash| {
        w.raw(hash);
    });
}

fn write_set(w: &mut Writer, set: Option<&SetEntry>) {
    w.option(set, |w, set| set.write(w));
}

impl Canonical for TeamOp {
    fn write(&self, w: &mut Writer) {
        match self {
            TeamOp::Genesis {
                person,
                name,
                recovery,
                first,
                owners,
            } => {
                w.u8(0).raw(person).bytes(name.as_bytes());
                recovery.write(w);
                first.write(w);
                owners.write(w);
            }
            TeamOp::Change(change) => {
                w.u8(1);
                change.write(w);
            }
            TeamOp::Propose { ops, set } => {
                w.u8(2).list(ops);
                write_set(w, set.as_ref());
            }
            TeamOp::Approve { proposals, set } => {
                w.u8(3);
                write_hashes(w, proposals);
                write_set(w, set.as_ref());
            }
            TeamOp::Withdraw { proposals } => {
                w.u8(4);
                write_hashes(w, proposals);
            }
            TeamOp::NewEpoch { epoch, commitment } => {
                w.u8(5).u32(*epoch).raw(commitment);
            }
            TeamOp::Confirm { device, set } => {
                w.u8(6).raw(device);
                write_set(w, set.as_ref());
            }
            TeamOp::Veto { set } => {
                w.u8(7);
                set.write(w);
            }
            TeamOp::Released { number, hash } => {
                w.u8(8).u64(*number).raw(hash);
            }
            TeamOp::Void(void) => {
                w.u8(9);
                void.write(w);
            }
        }
    }

    fn read(r: &mut Reader) -> Result<Self> {
        Ok(match r.u8()? {
            0 => TeamOp::Genesis {
                person: r.array()?,
                name: r.string()?,
                recovery: Canonical::read(r)?,
                first: Canonical::read(r)?,
                owners: Canonical::read(r)?,
            },
            1 => TeamOp::Change(Canonical::read(r)?),
            2 => TeamOp::Propose {
                ops: r.list()?,
                set: r.option(SetEntry::read)?,
            },
            3 => TeamOp::Approve {
                proposals: hashes(r)?,
                set: r.option(SetEntry::read)?,
            },
            4 => TeamOp::Withdraw {
                proposals: hashes(r)?,
            },
            5 => TeamOp::NewEpoch {
                epoch: r.u32()?,
                commitment: r.array()?,
            },
            6 => TeamOp::Confirm {
                device: r.array()?,
                set: r.option(SetEntry::read)?,
            },
            7 => TeamOp::Veto {
                set: Canonical::read(r)?,
            },
            8 => TeamOp::Released {
                number: r.u64()?,
                hash: r.array()?,
            },
            9 => TeamOp::Void(Canonical::read(r)?),
            _ => return Err(Error::Malformed),
        })
    }
}

impl Canonical for FolderOp {
    fn write(&self, w: &mut Writer) {
        match self {
            FolderOp::Create {
                name,
                members,
                owners,
            } => {
                w.u8(0).bytes(name.as_bytes()).list(members);
                owners.write(w);
            }
            FolderOp::Grant { member } => {
                w.u8(1);
                member.write(w);
            }
            FolderOp::Revoke { device } => {
                w.u8(2).raw(device);
            }
            FolderOp::NewEpoch { epoch, commitment } => {
                w.u8(3).u32(*epoch).raw(commitment);
            }
            FolderOp::Owners(set) => {
                w.u8(4);
                set.write(w);
            }
            FolderOp::Void(void) => {
                w.u8(5);
                void.write(w);
            }
        }
    }

    fn read(r: &mut Reader) -> Result<Self> {
        Ok(match r.u8()? {
            0 => FolderOp::Create {
                name: r.string()?,
                members: r.list()?,
                owners: Canonical::read(r)?,
            },
            1 => FolderOp::Grant {
                member: Canonical::read(r)?,
            },
            2 => FolderOp::Revoke { device: r.array()? },
            3 => FolderOp::NewEpoch {
                epoch: r.u32()?,
                commitment: r.array()?,
            },
            4 => FolderOp::Owners(Canonical::read(r)?),
            5 => FolderOp::Void(Canonical::read(r)?),
            _ => return Err(Error::Malformed),
        })
    }
}

impl Canonical for Op {
    fn write(&self, w: &mut Writer) {
        match self {
            Op::Team(op) => {
                w.u8(0);
                op.write(w);
            }
            Op::Folder(op) => {
                w.u8(1);
                op.write(w);
            }
        }
    }

    fn read(r: &mut Reader) -> Result<Self> {
        Ok(match r.u8()? {
            0 => Op::Team(Canonical::read(r)?),
            1 => Op::Folder(Canonical::read(r)?),
            _ => return Err(Error::Malformed),
        })
    }
}
