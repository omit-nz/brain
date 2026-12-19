//! The state of a team log: who is in the team, which computers they have, who may do what, and
//! what waits for a second owner's yes. One `apply` per entry, in log order.

use crate::roster::check::{self, Last, rule};
use crate::roster::{Device, Held, Op, Proposable, Role, TeamOp};
use crate::{Clear, Id, IdentityPublic, Position, Refused, SignedOp};

/// The most computers a team holds, removed ones not counted. `AddDevice` refuses the next one.
/// It caps the computers of a team (the roster's `AddDevice`) and nothing more: it bounds no entry
/// size. A folder `FolderOp::Create` carries every `Member` whole and has its own size bound,
/// which Task 3 enforces.
pub const MOST_DEVICES: usize = 200;

/// A key the relay lists for a log, with what it may do there and until when (the relay's clock).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Listing {
    pub key: [u8; 32],
    pub right: Held,
    pub not_after: Option<u64>,
}

/// A person in the team.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    pub id: Id,
    pub name: String,
    pub role: Role,
}

/// A computer in the team now. It is unconfirmed until a confirmed owner computer other than itself
/// confirms it, and an unconfirmed computer approves nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Computer {
    pub person: Id,
    pub device: Device,
    pub confirmed: bool,
}

/// A computer the team removed. `until_seq` is the entry that removed it, the last one it reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removed {
    pub person: Id,
    pub device: Id,
    pub access: [u8; 32],
    pub until_seq: u64,
}

/// A `Propose` entry that no `Approve`, `Withdraw` or failing operation has ended yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposal {
    pub hash: [u8; 32],
    pub by: Id,
    pub ops: Vec<Proposable>,
}

/// Who signed an entry.
#[derive(Debug, Clone, Copy)]
enum Signer {
    #[expect(dead_code, reason = "read by the computer changes, the next branch")]
    Owner {
        device: Id,
        person: Id,
        confirmed: bool,
    },
    Member,
    Kit,
}

/// The team log's state.
#[derive(Debug, Clone)]
pub struct Team {
    org: Id,
    epoch: u32,
    last: Last,
    people: Vec<Person>,
    computers: Vec<Computer>,
    #[expect(dead_code, reason = "read by the computer changes, the next branch")]
    /// Each unconfirmed computer and the computer that added it.
    adders: Vec<(Id, Id)>,
    kit: Device,
    removed: Vec<Removed>,
    #[expect(dead_code, reason = "read by the computer changes, the next branch")]
    /// Removed computers and replaced kits, whose ids and keys are never listed again.
    retired: Vec<Device>,
    /// Every computer that was ever an owner's, which may have made a folder.
    ever_owners: Vec<(Id, IdentityPublic)>,
    pending: Vec<Proposal>,
}

/// Whether two records share an id or a key.
fn shares(a: &Device, b: &Device) -> bool {
    a.id == b.id || a.identity == b.identity || a.wrap == b.wrap || a.access == b.access
}

impl Team {
    /// The state after a log's first entry, which must be a `Genesis` at epoch 1.
    pub fn from_genesis(
        op: &SignedOp,
        position: &Position,
        clear: &Clear,
        hash: [u8; 32],
    ) -> Result<Team, Refused> {
        let Op::Team(TeamOp::Genesis {
            person,
            name,
            recovery,
            first,
        }) = &op.op
        else {
            return rule("kind");
        };
        let start = (position.seq, position.prev) == (1, [0; 32]);
        if position.log != position.org || !start {
            return rule("position");
        }
        if op.by != first.id {
            return rule("unlisted");
        }
        op.verify(&first.identity, position, clear)?;
        check::epoch(1, None, position, clear)?;
        check::wraps(clear, 2)?;
        if shares(recovery, first) {
            return rule("listed");
        }
        Ok(Team {
            org: position.org,
            epoch: 1,
            last: Last {
                seq: position.seq,
                hash,
            },
            people: vec![Person {
                id: *person,
                name: name.clone(),
                role: Role::Owner,
            }],
            computers: vec![Computer {
                person: *person,
                device: first.clone(),
                confirmed: true,
            }],
            adders: Vec::new(),
            kit: recovery.clone(),
            removed: Vec::new(),
            retired: Vec::new(),
            ever_owners: vec![(first.id, first.identity.clone())],
            pending: Vec::new(),
        })
    }

    /// Takes the next entry in log order, or says why not and changes nothing. The caller checks
    /// the hash chain and leaves no control entry out: a gap is all this can see of one.
    pub fn apply(
        &mut self,
        op: &SignedOp,
        position: &Position,
        clear: &Clear,
        hash: [u8; 32],
    ) -> Result<(), Refused> {
        let Op::Team(team_op) = &op.op else {
            return rule("kind");
        };
        self.last.precedes(position, self.org, self.org)?;
        let (signer, identity) = self.signer(op.by)?;
        op.verify(identity, position, clear)?;
        self.authorise(signer, team_op)?;
        let starts = match team_op {
            TeamOp::NewEpoch { epoch } => Some(*epoch),
            _ => None,
        };
        check::epoch(self.epoch, starts, position, clear)?;

        // Checked whole on a copy, so a refused entry changes nothing.
        let mut next = self.clone();
        let recipients = next.take(team_op)?;
        check::wraps(clear, recipients)?;
        next.last = Last {
            seq: position.seq,
            hash,
        };
        next.note_owners();
        *self = next;
        Ok(())
    }

    fn signer(&self, by: Id) -> Result<(Signer, &IdentityPublic), Refused> {
        if by == self.kit.id {
            return Ok((Signer::Kit, &self.kit.identity));
        }
        let Some(computer) = self.computer(by) else {
            return rule("unlisted");
        };
        let signer = match self.role(computer.person) {
            Some(Role::Owner) => Signer::Owner {
                device: by,
                person: computer.person,
                confirmed: computer.confirmed,
            },
            _ => Signer::Member,
        };
        Ok((signer, &computer.device.identity))
    }

    /// Who may write what: owners everything, members nothing, and the recovery kit only what
    /// gets a team back.
    fn authorise(&self, signer: Signer, op: &TeamOp) -> Result<(), Refused> {
        match (signer, op) {
            (_, TeamOp::Genesis { .. }) => rule("genesis"),
            (Signer::Member, _) => rule("not an owner"),
            (Signer::Kit, TeamOp::Approve { .. }) => Ok(()),
            (Signer::Kit, TeamOp::Change(Proposable::ReplaceRecovery { .. })) => Ok(()),
            (Signer::Kit, TeamOp::Change(Proposable::AddDevice { person, .. }))
                if self.role(*person) == Some(Role::Owner) =>
            {
                Ok(())
            }
            (Signer::Kit, _) => rule("recovery key"),
            (Signer::Owner { .. }, _) => Ok(()),
        }
    }

    /// Writes an authorised operation into the state and says how many new recipients it has.
    fn take(&mut self, op: &TeamOp) -> Result<usize, Refused> {
        match op {
            TeamOp::NewEpoch { epoch } => {
                self.epoch = *epoch;
                Ok(self.computers.len() + 1)
            }
            TeamOp::Change(_) | TeamOp::Confirm { .. } => todo!("Task 3: changes"),
            TeamOp::Propose { .. } | TeamOp::Approve { .. } | TeamOp::Withdraw { .. } => {
                todo!("Task 3: proposals")
            }
            TeamOp::Genesis { .. } => rule("genesis"),
        }
    }

    fn computer(&self, device: Id) -> Option<&Computer> {
        self.computers.iter().find(|c| c.device.id == device)
    }

    fn role(&self, person: Id) -> Option<Role> {
        self.people.iter().find(|p| p.id == person).map(|p| p.role)
    }

    fn note_owners(&mut self) {
        for c in &self.computers {
            let owner = self
                .people
                .iter()
                .any(|p| p.id == c.person && p.role == Role::Owner);
            if owner && !self.ever_owners.iter().any(|(id, _)| *id == c.device.id) {
                self.ever_owners
                    .push((c.device.id, c.device.identity.clone()));
            }
        }
    }

    /// The keys the relay should list on the team log, as the state leaves them.
    pub fn access_list(&self) -> Vec<Listing> {
        let listing = |key, right| Listing {
            key,
            right,
            not_after: None,
        };
        let computers = self.computers.iter().map(|c| {
            let right = match self.role(c.person) {
                Some(Role::Owner) => Held::Admin,
                _ => Held::Read,
            };
            listing(c.device.access, right)
        });
        let removed = self.removed.iter().map(|r| {
            let until_seq = r.until_seq;
            listing(r.access, Held::Removed { until_seq })
        });
        computers
            .chain([listing(self.kit.access, Held::Recover)])
            .chain(removed)
            .collect()
    }

    pub fn epoch(&self) -> u32 {
        self.epoch
    }

    /// The organisation, which is also the id of the team log.
    pub fn org(&self) -> Id {
        self.org
    }

    /// Every person, with the role they hold now.
    pub fn people(&self) -> Vec<Person> {
        self.people.clone()
    }

    /// Every computer not removed.
    pub fn computers(&self) -> Vec<Computer> {
        self.computers.clone()
    }

    pub fn removed(&self) -> Vec<Removed> {
        self.removed.clone()
    }

    /// The recovery kit's computer.
    pub fn kit(&self) -> &Device {
        &self.kit
    }

    pub fn pending(&self) -> Vec<Proposal> {
        self.pending.clone()
    }
}
