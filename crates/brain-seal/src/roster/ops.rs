//! What a control entry says: the operations of a team log and of a folder log, with the one
//! encoding each is signed in.

use crate::codec::{Canonical, Reader, Writer};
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

/// A change to who is in the team, which computers they have, or the recovery kit.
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

/// No variant holds a `TeamOp`, so decoding one never recurses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TeamOp {
    Genesis {
        person: Id,
        name: String,
        recovery: Device,
        first: Device,
    },
    Change(Proposable),
    /// `void_from` is the first entry whose control entries, up to this one, no longer count. The
    /// log's first entry is never voided, so it is above 1.
    NewEpoch {
        epoch: u32,
        void_from: Option<u64>,
    },
    Confirm {
        device: Id,
    },
    /// The rules the team is held to from here on.
    Rules {
        version: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderOp {
    Create {
        name: String,
        members: Vec<Member>,
    },
    Grant {
        member: Member,
    },
    Revoke {
        device: Id,
    },
    /// `void_from` as in a team log's.
    NewEpoch {
        epoch: u32,
        void_from: Option<u64>,
    },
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

fn write_epoch(w: &mut Writer, tag: u8, epoch: u32, void_from: Option<u64>) {
    w.u8(tag).u32(epoch).option(void_from.as_ref(), |w, seq| {
        w.u64(*seq);
    });
}

impl Canonical for TeamOp {
    fn write(&self, w: &mut Writer) {
        match self {
            TeamOp::Genesis {
                person,
                name,
                recovery,
                first,
            } => {
                w.u8(0).raw(person).bytes(name.as_bytes());
                recovery.write(w);
                first.write(w);
            }
            TeamOp::Change(change) => {
                w.u8(1);
                change.write(w);
            }
            TeamOp::NewEpoch { epoch, void_from } => write_epoch(w, 2, *epoch, *void_from),
            TeamOp::Confirm { device } => {
                w.u8(3).raw(device);
            }
            TeamOp::Rules { version } => {
                w.u8(4).u32(*version);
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
            },
            1 => TeamOp::Change(Canonical::read(r)?),
            2 => TeamOp::NewEpoch {
                epoch: r.u32()?,
                void_from: r.option(Reader::u64)?,
            },
            3 => TeamOp::Confirm { device: r.array()? },
            4 => TeamOp::Rules { version: r.u32()? },
            _ => return Err(Error::Malformed),
        })
    }
}

impl Canonical for FolderOp {
    fn write(&self, w: &mut Writer) {
        match self {
            FolderOp::Create { name, members } => {
                w.u8(0).bytes(name.as_bytes()).list(members);
            }
            FolderOp::Grant { member } => {
                w.u8(1);
                member.write(w);
            }
            FolderOp::Revoke { device } => {
                w.u8(2).raw(device);
            }
            FolderOp::NewEpoch { epoch, void_from } => write_epoch(w, 3, *epoch, *void_from),
        }
    }

    fn read(r: &mut Reader) -> Result<Self> {
        Ok(match r.u8()? {
            0 => FolderOp::Create {
                name: r.string()?,
                members: r.list()?,
            },
            1 => FolderOp::Grant {
                member: Canonical::read(r)?,
            },
            2 => FolderOp::Revoke { device: r.array()? },
            3 => FolderOp::NewEpoch {
                epoch: r.u32()?,
                void_from: r.option(Reader::u64)?,
            },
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
