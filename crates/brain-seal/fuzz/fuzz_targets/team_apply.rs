#![no_main]

use std::sync::LazyLock;

use arbitrary::Arbitrary;
use brain_seal::{
    Computer, Device, Held, Listing, Op, Person, Position, Proposable, Proposal, Removed, Role,
    Team, TeamOp,
};

#[path = "../pool.rs"]
mod pool;

use pool::{ORG, Pool, clear};

static POOL: LazyLock<Pool> = LazyLock::new(Pool::new);

#[derive(Debug, Arbitrary)]
enum Change {
    Add(u8, u8),
    Remove(u8),
    Role(u8, bool),
    Kit(u8),
}

#[derive(Debug, Arbitrary)]
enum Kind {
    Change(Change),
    Propose(Vec<Change>),
    Approve(Vec<u8>),
    Withdraw(Vec<u8>),
    NewEpoch(u32),
    Confirm(u8),
}

#[derive(Debug, Arbitrary)]
struct Step {
    by: u8,
    /// Whose access key sent it, its signer's unless given.
    author: Option<u8>,
    kind: Kind,
    wraps: u8,
    from: Option<u32>,
}

fn proposable(change: &Change) -> Proposable {
    match *change {
        Change::Add(person, n) => Proposable::AddDevice {
            person: [person % 4; 16],
            name: String::new(),
            device: POOL.device(n),
        },
        Change::Remove(n) => Proposable::RemoveDevice {
            device: POOL.device(n).id,
        },
        Change::Role(person, owner) => Proposable::SetRole {
            person: [person % 4; 16],
            role: if owner { Role::Owner } else { Role::Member },
        },
        Change::Kit(n) => Proposable::ReplaceRecovery {
            device: POOL.device(n),
        },
    }
}

fn position(seq: u64, epoch: u32) -> Position {
    Position {
        org: ORG,
        log: ORG,
        seq,
        prev: [seq.saturating_sub(1) as u8; 32],
        epoch,
    }
}

/// All a reader can ask of a team, so a refused entry that changed any of it is seen.
#[derive(Debug, PartialEq)]
struct State {
    listed: Vec<Listing>,
    epoch: u32,
    pending: Vec<Proposal>,
    people: Vec<Person>,
    computers: Vec<Computer>,
    removed: Vec<Removed>,
    kit: Device,
}

fn state(team: &Team) -> State {
    State {
        listed: team.access_list(),
        epoch: team.epoch(),
        pending: team.pending(),
        people: team.people(),
        computers: team.computers(),
        removed: team.removed(),
        kit: team.kit().clone(),
    }
}

libfuzzer_sys::fuzz_target!(|steps: Vec<Step>| {
    let genesis = Op::Team(TeamOp::Genesis {
        person: [0; 16],
        name: String::new(),
        recovery: POOL.device(5),
        first: POOL.device(0),
    });
    let (at, first) = (position(1, 1), clear(2, None));
    let signed = POOL.sign(0, genesis, &at, &first);
    let mut team = Team::from_genesis(&signed, &at, &first, [1; 32], POOL.device(0).access).unwrap();
    // The hashes a later step can name.
    let mut asked: Vec<[u8; 32]> = Vec::new();
    for (seq, step) in (2..).zip(steps.into_iter().take(32)) {
        let named = |picks: &[u8]| {
            let of = |pick: &u8| asked.get(usize::from(*pick) % asked.len().max(1)).copied();
            picks.iter().take(4).filter_map(of).collect::<Vec<_>>()
        };
        let op = match &step.kind {
            Kind::Change(change) => TeamOp::Change(proposable(change)),
            Kind::Propose(changes) => TeamOp::Propose {
                ops: changes.iter().take(4).map(proposable).collect(),
            },
            Kind::Approve(picks) => TeamOp::Approve {
                proposals: named(picks),
            },
            Kind::Withdraw(picks) => TeamOp::Withdraw {
                proposals: named(picks),
            },
            Kind::NewEpoch(epoch) => TeamOp::NewEpoch { epoch: *epoch },
            Kind::Confirm(n) => TeamOp::Confirm {
                device: POOL.device(*n).id,
            },
        };
        let epoch = match op {
            TeamOp::NewEpoch { epoch } => epoch,
            _ => team.epoch(),
        };
        let (at, part) = (position(seq, epoch), clear(step.wraps, step.from));
        let signed = POOL.sign(step.by, Op::Team(op), &at, &part);
        let hash = [seq as u8; 32];
        let before = state(&team);
        let author = POOL.device(step.author.unwrap_or(step.by)).access;
        let taken = team.apply(&signed, &at, &part, hash, author);
        // Only an owner's computer or the kit may ever have an entry taken.
        let signer = POOL.device(step.by).access;
        let held = before.listed.iter().find(|l| l.key == signer).map(|l| l.right);
        assert!(taken.is_err() || matches!(held, Some(Held::Admin | Held::Recover)));
        // It is sent by its signer, but an approval of the kit's by an owner's computer.
        let owner = |person| before.people.iter().any(|p| p.id == person && p.role == Role::Owner);
        let sent = match (held, &step.kind) {
            (Some(Held::Recover), Kind::Approve(_)) => {
                before.computers.iter().any(|c| c.confirmed && c.device.access == author && owner(c.person))
            }
            _ => author == signer,
        };
        assert!(taken.is_err() || sent);
        if taken.is_err() {
            assert_eq!(before, state(&team));
        } else if matches!(step.kind, Kind::Propose(_)) {
            asked.push(hash);
        }
        assert!(team.epoch() >= before.epoch);
        let keys: Vec<_> = team.access_list().iter().map(|l| l.key).collect();
        assert!((1..keys.len()).all(|at| !keys[..at].contains(&keys[at])));
    }
});
