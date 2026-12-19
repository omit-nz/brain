//! Computers with real keys, and a team log that numbers and chains its entries. The clear part
//! of an entry holds junk of the right shape: the roster counts wraps and cannot open them.

use brain_seal::{
    Clear, Device, DeviceSeed, Id, IdentityKey, Op, Position, Refused, SignedOp, Team, TeamOp,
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

pub const ADA: Id = [0xa0; 16];
pub const CY: Id = [0xc0; 16];

/// The wraps a `NewEpoch` to `n` recipients carries, with a back link from `from`.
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
            team: Team::from_genesis(&first.op, &first.position, &first.clear, first.hash)
                .expect("a genesis"),
            seq: 1,
        }
    }

    pub fn entry(&self, by: &Pc, op: TeamOp, clear: Clear) -> Entry {
        let epoch = match op {
            TeamOp::NewEpoch { epoch } => epoch,
            _ => self.team.epoch(),
        };
        entry(ORG, self.seq + 1, epoch, by, Op::Team(op), clear)
    }

    pub fn apply(&mut self, e: &Entry) -> Result<[u8; 32], Refused> {
        // A refused entry is still in the log, and the next one follows it.
        self.seq += 1;
        self.team
            .apply(&e.op, &e.position, &e.clear, e.hash)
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
