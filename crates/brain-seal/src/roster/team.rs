//! The state of a team log: who is in the team, which computers they have, who may do what, and
//! what only the recovery kit gives. One `apply` per entry, in log order.

use std::sync::Arc;

use crate::roster::check::{self, Last, Taken, rule};
use crate::roster::{Device, Held, Member, Op, Proposable, Role, TeamOp};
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
/// confirms it, and an unconfirmed computer writes nothing.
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

/// A computer as an entry listed it: who signed that entry and where it is in the log. Whose it is
/// is known of a team's computers only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Added {
    pub by: Id,
    pub seq: u64,
    pub device: Id,
    pub computer: String,
    pub person: Option<(Id, String)>,
}

/// Who signed an entry.
#[derive(Debug, Clone, Copy)]
enum Signer {
    Owner { confirmed: bool },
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
    /// Every kit the team has held, the one it holds now last.
    kits: Vec<Device>,
    removed: Vec<Removed>,
    /// Removed computers and replaced kits, whose ids and keys are never listed again.
    retired: Vec<Device>,
    /// Every computer that was ever an owner's, which may have made a folder.
    ever_owners: Vec<Device>,
    /// Every operation this state is made of, from the `Genesis`.
    log: Arc<Vec<Taken<TeamOp>>>,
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
        let Op::Team(
            genesis @ TeamOp::Genesis {
                recovery, first, ..
            },
        ) = &op.op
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
        check::wrap_key(&recovery.wrap)?;
        check::wrap_key(&first.wrap)?;
        let taken = Taken {
            op: genesis.clone(),
            by: op.by,
            at: Last {
                seq: position.seq,
                hash,
            },
        };
        let mut team = Team::begin(position.org, &taken)?;
        team.log = Arc::new(vec![taken]);
        Ok(team)
    }

    /// The state a `Genesis` that was judged makes.
    fn begin(org: Id, genesis: &Taken<TeamOp>) -> Result<Team, Refused> {
        let TeamOp::Genesis {
            person,
            name,
            recovery,
            first,
        } = &genesis.op
        else {
            return rule("kind");
        };
        Ok(Team {
            org,
            epoch: 1,
            last: genesis.at,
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
            kits: vec![recovery.clone()],
            removed: Vec::new(),
            retired: Vec::new(),
            ever_owners: vec![first.clone()],
            log: Arc::default(),
        })
    }

    /// Takes the next entry in log order, or says why not and changes nothing. The caller checks
    /// the hash chain and leaves no control entry out: a gap is all this can see of one. A voiding
    /// `NewEpoch` is judged by the state before the entry it names, and is the next one after that.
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
        let mut next = match team_op {
            TeamOp::NewEpoch {
                void_from: Some(from),
                ..
            } => {
                let kept = check::before(&self.log, *from, position)?;
                let kits = self.kits.iter().rev().map(|k| (k.id, &k.identity));
                check::void_by_kit(op, kits, position, clear)?;
                self.again(kept)?
            }
            _ => self.clone(),
        };
        let (signer, identity) = next.signer(op.by)?;
        op.verify(identity, position, clear)?;
        next.authorise(signer, team_op)?;
        let kit = (next.kit().id, &next.kit().identity);
        if matches!(team_op, TeamOp::Rules { .. }) {
            // A later version may ask for more than the kit, which is no reason not to stop.
            if !op.approvals.iter().any(|approval| {
                approval.by == kit.0 && op.verify_approval(approval, kit.1, position, clear).is_ok()
            }) {
                return rule("kit approval");
            }
        } else {
            check::approved(op, next.needs_kit(team_op), kit, position, clear)?;
        }
        let starts = match team_op {
            TeamOp::NewEpoch { epoch, .. } => Some(*epoch),
            _ => None,
        };
        check::epoch(next.epoch, starts, position, clear)?;

        // Checked whole on a copy, so a refused entry changes nothing.
        let taken = Taken {
            op: team_op.clone(),
            by: op.by,
            at: Last {
                seq: position.seq,
                hash,
            },
        };
        let recipients = next.take(signer, &taken)?;
        check::wraps(clear, recipients)?;
        *self = next;
        Arc::make_mut(&mut self.log).push(taken);
        Ok(())
    }

    /// The state `log`, the first of what this one took, leads to.
    fn again(&self, log: &[Taken<TeamOp>]) -> Result<Team, Refused> {
        let Some((genesis, rest)) = log.split_first() else {
            return rule("void");
        };
        let mut team = Team::begin(self.org, genesis)?;
        for taken in rest {
            let (signer, _) = team.signer(taken.by)?;
            team.take(signer, taken)?;
        }
        team.log = Arc::new(log.to_vec());
        Ok(team)
    }

    fn signer(&self, by: Id) -> Result<(Signer, &IdentityPublic), Refused> {
        if by == self.kit().id {
            return Ok((Signer::Kit, &self.kit().identity));
        }
        let Some(computer) = self.computer(by) else {
            return rule("unlisted");
        };
        let signer = match self.role(computer.person) {
            Some(Role::Owner) => Signer::Owner {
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
            (Signer::Kit, TeamOp::NewEpoch { .. }) => Ok(()),
            (Signer::Kit, TeamOp::Change(Proposable::AddDevice { person, .. }))
                if self.role(*person) == Some(Role::Owner) =>
            {
                Ok(())
            }
            (Signer::Kit, _) => rule("recovery key"),
            // Until another owner computer vouches for it, it could be anyone's.
            (Signer::Owner { confirmed: false }, _) => rule("unconfirmed"),
            (Signer::Owner { .. }, _) => Ok(()),
        }
    }

    /// Whether `op` could shut an owner out, which takes the kit too.
    pub fn needs_kit(&self, op: &TeamOp) -> bool {
        match op {
            TeamOp::Change(Proposable::ReplaceRecovery { .. }) | TeamOp::Rules { .. } => true,
            TeamOp::NewEpoch { void_from, .. } => void_from.is_some(),
            TeamOp::Change(Proposable::SetRole { person, role }) => {
                *role != Role::Owner && self.role(*person) == Some(Role::Owner)
            }
            TeamOp::Change(Proposable::RemoveDevice { device }) => {
                self.computer(*device).is_some_and(|target| {
                    target.confirmed && self.role(target.person) == Some(Role::Owner)
                })
            }
            TeamOp::Change(Proposable::AddDevice { .. })
            | TeamOp::Confirm { .. }
            | TeamOp::Genesis { .. } => false,
        }
    }

    /// Writes an authorised operation into the state and says how many new recipients it has.
    fn take(&mut self, signer: Signer, taken: &Taken<TeamOp>) -> Result<usize, Refused> {
        let recipients = match &taken.op {
            TeamOp::Change(change) => {
                let by_kit = matches!(signer, Signer::Kit);
                self.change(change, by_kit, taken.at.seq)?
            }
            TeamOp::NewEpoch { epoch, .. } => {
                self.epoch = *epoch;
                self.computers.len() + 1
            }
            TeamOp::Confirm { device } => {
                if taken.by == *device {
                    return rule("confirm");
                }
                let unconfirmed = self
                    .computers
                    .iter_mut()
                    .find(|c| c.device.id == *device && !c.confirmed);
                let Some(computer) = unconfirmed else {
                    return rule("confirm");
                };
                computer.confirmed = true;
                0
            }
            TeamOp::Rules { version: 1 } => 0,
            TeamOp::Rules { .. } => return Err(Refused::Newer),
            TeamOp::Genesis { .. } => return rule("genesis"),
        };
        self.last = taken.at;
        self.note_owners();
        Ok(recipients)
    }

    /// One change. A computer the recovery kit adds is born confirmed and is never one too many.
    fn change(&mut self, change: &Proposable, by_kit: bool, seq: u64) -> Result<usize, Refused> {
        match change {
            Proposable::AddDevice {
                person,
                name,
                device,
            } => {
                if !by_kit && self.computers.len() >= MOST_DEVICES {
                    return rule("full");
                }
                self.unlisted(device)?;
                if self.role(*person).is_none() {
                    self.people.push(Person {
                        id: *person,
                        name: name.clone(),
                        role: Role::Member,
                    });
                }
                self.computers.push(Computer {
                    person: *person,
                    device: device.clone(),
                    confirmed: by_kit,
                });
                Ok(1)
            }
            Proposable::RemoveDevice { device } => {
                if *device == self.kit().id {
                    return rule("recovery key");
                }
                let Some(at) = self.computers.iter().position(|c| c.device.id == *device) else {
                    return rule("unknown computer");
                };
                let gone = self.computers.remove(at);
                if self.owners() == 0 {
                    return rule("last owner");
                }
                self.removed.push(Removed {
                    person: gone.person,
                    device: gone.device.id,
                    access: gone.device.access,
                    until_seq: seq,
                });
                self.retired.push(gone.device);
                Ok(0)
            }
            Proposable::SetRole { person, role } => {
                let Some(found) = self.people.iter_mut().find(|p| p.id == *person) else {
                    return rule("unknown person");
                };
                found.role = *role;
                if self.owners() == 0 {
                    return rule("last owner");
                }
                Ok(0)
            }
            Proposable::ReplaceRecovery { device } => {
                self.unlisted(device)?;
                self.retired.push(self.kit().clone());
                self.kits.push(device.clone());
                Ok(1)
            }
        }
    }

    /// Refuses a record sharing an id or a key with one the team lists or ever listed, or with a
    /// key nobody can wrap to.
    fn unlisted(&self, new: &Device) -> Result<(), Refused> {
        check::wrap_key(&new.wrap)?;
        let listed = self.computers.iter().map(|c| &c.device);
        if listed
            .chain(&self.retired)
            .chain([self.kit()])
            .any(|old| shares(old, new))
        {
            return rule("listed");
        }
        Ok(())
    }

    /// A computer that was ever an owner's, which may have made a folder.
    pub(super) fn owner_device(&self, device: Id) -> Option<&Device> {
        self.ever_owners.iter().find(|d| d.id == device)
    }

    /// Whether the team has ever held this kit, which may be a folder's `Recover` member.
    pub(super) fn held_kit(&self, kit: &Member) -> bool {
        self.kits.iter().any(|k| {
            (k.id, &k.identity, &k.wrap, k.access)
                == (kit.device, &kit.identity, &kit.wrap, kit.access)
        })
    }

    fn computer(&self, device: Id) -> Option<&Computer> {
        self.computers.iter().find(|c| c.device.id == device)
    }

    fn role(&self, person: Id) -> Option<Role> {
        self.people.iter().find(|p| p.id == person).map(|p| p.role)
    }

    /// The owners: people with the role and a confirmed computer to use it from.
    fn owners(&self) -> usize {
        self.people
            .iter()
            .filter(|p| p.role == Role::Owner)
            .filter(|p| {
                self.computers
                    .iter()
                    .any(|c| c.person == p.id && c.confirmed)
            })
            .count()
    }

    fn note_owners(&mut self) {
        for c in self.computers.iter().filter(|c| c.confirmed) {
            let owner = self
                .people
                .iter()
                .any(|p| p.id == c.person && p.role == Role::Owner);
            if owner && !self.ever_owners.iter().any(|d| d.id == c.device.id) {
                self.ever_owners.push(c.device.clone());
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
                Some(Role::Owner) if c.confirmed => Held::Admin,
                _ => Held::Read,
            };
            listing(c.device.access, right)
        });
        let removed = self.removed.iter().map(|r| {
            let until_seq = r.until_seq;
            listing(r.access, Held::Removed { until_seq })
        });
        computers
            .chain([listing(self.kit().access, Held::Recover)])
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

    /// Every removed computer and replaced kit.
    pub fn retired(&self) -> &[Device] {
        &self.retired
    }

    /// Every computer the team has listed, in log order, the first one by itself.
    pub fn added(&self) -> Vec<Added> {
        let added = |taken: &Taken<TeamOp>| {
            let (person, name, device) = match &taken.op {
                TeamOp::Genesis {
                    person,
                    name,
                    first,
                    ..
                } => (person, name, first),
                TeamOp::Change(Proposable::AddDevice {
                    person,
                    name,
                    device,
                }) => (person, name, device),
                _ => return None,
            };
            Some(Added {
                by: taken.by,
                seq: taken.at.seq,
                device: device.id,
                computer: device.computer.clone(),
                person: Some((*person, name.clone())),
            })
        };
        self.log.iter().filter_map(added).collect()
    }

    /// Every kit the team has held, the one it holds now last.
    pub fn kits(&self) -> &[Device] {
        &self.kits
    }

    /// The recovery kit's computer.
    pub fn kit(&self) -> &Device {
        self.kits.last().expect("a team is made with a kit")
    }
}
