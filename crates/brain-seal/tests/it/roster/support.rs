//! Computers with real keys, and a team log that numbers and chains its entries. The clear part
//! of an entry holds junk of the right shape: the roster counts wraps and cannot open them.

use brain_seal::{
    Act, ActorKind, Change, Changes, Clear, Device, DeviceSeed, Id, IdentityKey, Op, Position,
    Proposable, Refused, Role, SignedOp, Team, TeamOp, WrapPublic,
};
use sha2::{Digest, Sha256};

pub const ORG: Id = [0x22; 16];

pub struct Pc {
    pub seed: DeviceSeed,
    pub key: IdentityKey,
    pub device: Device,
}

pub fn pc(n: u8) -> Pc {
    let seed = DeviceSeed::from_bytes(&[n; 32]);
    let key = seed.identity(ORG);
    let device = Device {
        id: [n; 16],
        computer: format!("pc {n}"),
        identity: key.public(),
        wrap: seed.wrap_key(ORG).1,
        access: seed.access(ORG).verifying_key().to_bytes(),
    };
    Pc { seed, key, device }
}

/// Wrap keys nothing can be sealed to: no ML-KEM key, and an X25519 point of small order.
pub fn no_wrap_keys() -> [WrapPublic; 2] {
    let junk = WrapPublic(Box::new([0xff; 1216]));
    let mut small = pc(5).device.wrap;
    small.0[1184..].fill(0);
    [junk, small]
}

pub const ADA: Id = [0xa0; 16];
pub const BO: Id = [0xb0; 16];
pub const CY: Id = [0xc0; 16];

pub fn add(person: Id, pc: &Pc) -> Proposable {
    Proposable::AddDevice {
        person,
        name: format!("person {:x}", person[0]),
        device: pc.device.clone(),
    }
}

pub fn remove(pc: &Pc) -> Proposable {
    Proposable::RemoveDevice {
        device: pc.device.id,
    }
}

pub fn role(person: Id, role: Role) -> Proposable {
    Proposable::SetRole { person, role }
}

pub fn kit(pc: &Pc) -> Proposable {
    Proposable::ReplaceRecovery {
        device: pc.device.clone(),
    }
}

pub fn change(proposable: Proposable) -> TeamOp {
    TeamOp::Change(proposable)
}

/// A batch of one change by `by`.
pub fn batch(by: u8) -> Changes {
    Changes {
        device: pc(by).device.id,
        at_ms: 1,
        changes: vec![Change {
            actor: ActorKind::Agent,
            act: Act::Delete {
                file: [1; 16],
                base: 1,
            },
        }],
    }
}

/// A clear part of `wraps` wraps, with a back link from `from`.
pub fn clear(wraps: usize, from: Option<u32>) -> Clear {
    Clear {
        wraps: vec![vec![7; 8]; wraps],
        back: from.map(|from| [&[1][..], &from.to_be_bytes(), &[0; 8]].concat()),
    }
}

/// An entry as `apply` takes it.
#[derive(Clone)]
pub struct Entry {
    pub op: SignedOp,
    pub position: Position,
    pub clear: Clear,
    pub hash: [u8; 32],
    pub author: [u8; 32],
}

pub fn entry(log: Id, seq: u64, epoch: u32, by: &Pc, op: Op, clear: Clear) -> Entry {
    let position = Position {
        org: ORG,
        log,
        seq,
        prev: match seq {
            1 => [0; 32],
            _ => hash_of(log, seq - 1),
        },
        epoch,
    };
    Entry {
        op: SignedOp::new(op, by.device.id, &by.key, &position, &clear),
        position,
        clear,
        hash: hash_of(log, seq),
        author: by.device.access,
    }
}

pub fn hash_of(log: Id, seq: u64) -> [u8; 32] {
    Sha256::digest([&log[..], &seq.to_be_bytes()].concat()).into()
}

pub struct TeamLog {
    pub team: Team,
    pub seq: u64,
}

impl TeamLog {
    /// Ada's team: computer 1, and the recovery kit, computer 99.
    pub fn new() -> TeamLog {
        let first = genesis(&pc(1), &pc(99));
        TeamLog {
            team: Team::from_genesis(
                &first.op,
                &first.position,
                &first.clear,
                first.hash,
                first.author,
            )
            .expect("a genesis"),
            seq: 1,
        }
    }

    pub fn entry(&self, by: &Pc, op: TeamOp, clear: Clear) -> Entry {
        let epoch = match op {
            TeamOp::NewEpoch { epoch } => epoch,
            _ => self.team.epoch(),
        };
        let by_kit = by.device.id == self.team.kit().id && matches!(op, TeamOp::Approve { .. });
        let mut made = entry(ORG, self.seq + 1, epoch, by, Op::Team(op), clear);
        // The kit signs an approval and an owner's computer sends it.
        if by_kit {
            made.author = self.an_owner().access;
        }
        made
    }

    fn an_owner(&self) -> Device {
        let people = self.team.people();
        let owns = |c: &brain_seal::Computer| {
            let owner = |p: &brain_seal::Person| p.id == c.person && p.role == Role::Owner;
            c.confirmed && people.iter().any(owner)
        };
        self.team.computers().into_iter().find(owns).unwrap().device
    }

    pub fn apply(&mut self, e: &Entry) -> Result<[u8; 32], Refused> {
        // A refused entry is still in the log, and the next one follows it.
        self.seq += 1;
        self.team
            .apply(&e.op, &e.position, &e.clear, e.hash, e.author)
            .map(|()| e.hash)
    }

    pub fn send(&mut self, by: &Pc, op: TeamOp, wraps: usize) -> Result<[u8; 32], Refused> {
        let back = matches!(op, TeamOp::NewEpoch { .. }).then(|| self.team.epoch());
        let e = self.entry(by, op, clear(wraps, back));
        self.apply(&e)
    }

    pub fn ok(&mut self, by: &Pc, op: TeamOp, wraps: usize) -> [u8; 32] {
        self.send(by, op, wraps).expect("an authorised operation")
    }

    /// Adds `new` for `person` and confirms it, in a team with one owner.
    pub fn join(&mut self, person: Id, new: &Pc) {
        self.ok(&pc(1), change(add(person, new)), 1);
        self.ok(
            &pc(1),
            TeamOp::Confirm {
                device: new.device.id,
            },
            0,
        );
    }

    /// Ada on computer 1 and Bo on computer 2 both own the team, and Cy on 3 is a member.
    pub fn two_owners() -> TeamLog {
        let mut log = TeamLog::new();
        log.join(BO, &pc(2));
        log.join(CY, &pc(3));
        log.ok(&pc(1), change(role(BO, Role::Owner)), 0);
        log
    }
}

pub fn genesis(first: &Pc, recovery: &Pc) -> Entry {
    let op = Op::Team(TeamOp::Genesis {
        person: ADA,
        name: "Ada".into(),
        recovery: recovery.device.clone(),
        first: first.device.clone(),
    });
    entry(ORG, 1, 1, first, op, clear(2, None))
}

pub fn refused(rule: &'static str) -> Result<[u8; 32], Refused> {
    Err(Refused::Rule(rule))
}
