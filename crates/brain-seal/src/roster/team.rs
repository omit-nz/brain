//! The state of a team log: who is in the team, which computers they have, who may do what, and
//! what waits for a second owner's yes. One `apply` per entry, in log order.

mod propose;

use crate::roster::check::{self, Last, rule};
use crate::roster::{Device, Held, Op, Proposable, Role, TeamOp};
use crate::{Clear, Id, IdentityPublic, Position, Refused, SignedOp};

/// The most computers a team holds, removed ones not counted. `AddDevice` refuses the next one,
/// but for 8 more that the recovery kit signs.
/// It caps the computers of a team (the roster's `AddDevice`) and nothing more: it bounds no entry
/// size. A folder `FolderOp::Create` carries every `Member` whole and has its own size bound,
/// which Task 3 enforces.
pub const MOST_DEVICES: usize = 200;

/// The places past the most a team or a folder lists, for what a recovery key adds and in a folder
/// for the key itself. It lets an owner back in and can revoke no one, so without them a full
/// list would shut out for good an owner who lost every computer.
pub(super) const KIT_PLACES: usize = 8;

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
    /// Whether a computer or a kit left since the epoch began.
    left_in_epoch: bool,
    last: Last,
    people: Vec<Person>,
    computers: Vec<Computer>,
    /// Each unconfirmed computer and the computer that added it.
    adders: Vec<(Id, Id)>,
    kit: Device,
    removed: Vec<Removed>,
    /// Removed computers and replaced kits, whose ids and keys are never listed again.
    retired: Vec<Device>,
    /// Every computer that was ever an owner's, which may have made a folder.
    ever_owners: Vec<Device>,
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
        author: [u8; 32],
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
        if author != first.access {
            return rule("author");
        }
        check::epoch(1, None, position, clear)?;
        check::wraps(clear, 2)?;
        if shares(recovery, first) {
            return rule("listed");
        }
        check::wrap_key(&recovery.wrap)?;
        check::wrap_key(&first.wrap)?;
        Ok(Team {
            org: position.org,
            epoch: 1,
            left_in_epoch: false,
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
            ever_owners: vec![first.clone()],
            pending: Vec::new(),
        })
    }

    /// Takes the next entry in log order, or says why not and changes nothing. The caller checks
    /// the hash chain and leaves no control entry out: a gap is all this can see of one. `author` is
    /// the access key that signed the entry, which the operation's own signature does not cover.
    pub fn apply(
        &mut self,
        op: &SignedOp,
        position: &Position,
        clear: &Clear,
        hash: [u8; 32],
        author: [u8; 32],
    ) -> Result<(), Refused> {
        let Op::Team(team_op) = &op.op else {
            return rule("kind");
        };
        self.last.precedes(position, self.org, self.org)?;
        let (_, identity) = self.signer(op.by)?;
        op.verify(identity, position, clear)?;
        let signer = self.allowed(team_op, op.by, author)?;
        let starts = match team_op {
            TeamOp::NewEpoch { epoch } => Some(*epoch),
            _ => None,
        };
        check::epoch(self.epoch, starts, position, clear)?;

        // Checked whole on a copy, so a refused entry changes nothing.
        let mut next = self.clone();
        let sent = (op.by, author);
        let recipients = next.take(signer, sent, team_op, position.seq, hash)?;
        check::wraps(clear, recipients)?;
        next.last = Last {
            seq: position.seq,
            hash,
        };
        next.note_owners();
        // Only a change to who is listed can leave a pending one impossible.
        if matches!(team_op, TeamOp::Change(_) | TeamOp::Approve { .. }) {
            next.lapse(position.seq);
        }
        *self = next;
        Ok(())
    }

    /// Who signed `op`, where this state lets them, and lets `author` send it for them.
    fn allowed(&self, op: &TeamOp, by: Id, author: [u8; 32]) -> Result<Signer, Refused> {
        let (signer, _) = self.signer(by)?;
        if !self.sends(signer, op, by, author) {
            return rule("author");
        }
        self.authorise(signer, op)?;
        Ok(signer)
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

    /// Whether `author` may send what `signer` signed: its own computer, and for an `Approve` the
    /// recovery kit signed any confirmed one of an owner's.
    fn sends(&self, signer: Signer, op: &TeamOp, by: Id, author: [u8; 32]) -> bool {
        match (signer, op) {
            (Signer::Kit, TeamOp::Approve { .. }) => self.computers.iter().any(|c| {
                let owners = c.confirmed && self.role(c.person) == Some(Role::Owner);
                owners && c.device.access == author
            }),
            (Signer::Kit, _) => self.kit.access == author,
            _ => self.computer(by).is_some_and(|c| c.device.access == author),
        }
    }

    /// Who may write what: owners everything, members nothing, and the recovery kit only what
    /// gets a team back. With two or more owners some changes also wait for a second yes.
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
            // Until another owner computer vouches for it, it could be anyone's.
            (
                Signer::Owner {
                    confirmed: false, ..
                },
                _,
            ) => rule("unconfirmed"),
            (Signer::Owner { device, person, .. }, TeamOp::Change(change))
                if self.owners() >= 2 && self.needs_second(change, device, person) =>
            {
                rule("second yes")
            }
            (Signer::Owner { .. }, _) => Ok(()),
        }
    }

    fn needs_second(&self, change: &Proposable, by: Id, by_person: Id) -> bool {
        match change {
            Proposable::AddDevice { .. } | Proposable::ReplaceRecovery { .. } => true,
            Proposable::SetRole { person, role } => {
                *role == Role::Owner || self.role(*person) == Some(Role::Owner)
            }
            Proposable::RemoveDevice { device } => self.computer(*device).is_some_and(|target| {
                self.role(target.person) == Some(Role::Owner)
                    && target.person != by_person
                    // Its adder takes back a computer nobody has confirmed.
                    && !self.adders.contains(&(*device, by))
            }),
        }
    }

    /// Writes an authorised operation into the state and says how many new recipients it has.
    /// `sent` is the id that signed it and the access key that sent it.
    fn take(
        &mut self,
        signer: Signer,
        sent: (Id, [u8; 32]),
        op: &TeamOp,
        seq: u64,
        hash: [u8; 32],
    ) -> Result<usize, Refused> {
        match op {
            TeamOp::Change(change) => {
                let adder = match signer {
                    Signer::Owner { device, .. } => Some(device),
                    Signer::Member | Signer::Kit => None,
                };
                self.change(change, adder, seq)
            }
            TeamOp::NewEpoch { epoch } => {
                self.epoch = *epoch;
                self.left_in_epoch = false;
                Ok(self.computers.len() + 1)
            }
            TeamOp::Confirm { device } => {
                if !matches!(signer, Signer::Owner { device: by, .. } if by != *device) {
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
                self.adders.retain(|(added, _)| added != device);
                Ok(0)
            }
            TeamOp::Propose { ops } => match signer {
                Signer::Owner { device, .. } => self.propose(device, ops, seq, hash),
                Signer::Member | Signer::Kit => rule("recovery key"),
            },
            TeamOp::Approve { proposals } => self.approve(sent, op, proposals, seq),
            TeamOp::Withdraw { proposals } => self.withdraw(signer, proposals),
            TeamOp::Genesis { .. } => rule("genesis"),
        }
    }

    /// One change, written alone or approved. `adder` is the computer that asked for it, none for
    /// the recovery kit, whose additions are born confirmed.
    fn change(
        &mut self,
        change: &Proposable,
        adder: Option<Id>,
        seq: u64,
    ) -> Result<usize, Refused> {
        match change {
            Proposable::AddDevice {
                person,
                name,
                device,
            } => {
                let kits = if adder.is_none() { KIT_PLACES } else { 0 };
                if self.computers.len() >= MOST_DEVICES + kits {
                    return rule("full");
                }
                self.unlisted(device)?;
                self.name_is_free(*person, name)?;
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
                    confirmed: adder.is_none(),
                });
                self.adders.extend(adder.map(|by| (device.id, by)));
                Ok(1)
            }
            Proposable::RemoveDevice { device } => {
                if *device == self.kit.id {
                    return rule("recovery key");
                }
                let Some(at) = self.computers.iter().position(|c| c.device.id == *device) else {
                    return rule("unknown computer");
                };
                let gone = self.computers.remove(at);
                if self.owners() == 0 {
                    return rule("last owner");
                }
                self.adders.retain(|(added, _)| added != device);
                self.removed.push(Removed {
                    person: gone.person,
                    device: gone.device.id,
                    access: gone.device.access,
                    until_seq: seq,
                });
                self.retired.push(gone.device);
                self.left_in_epoch = true;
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
                self.retired
                    .push(std::mem::replace(&mut self.kit, device.clone()));
                self.left_in_epoch = true;
                Ok(1)
            }
        }
    }

    /// Refuses a computer for `person`, called `name` if new, whose name is that of someone else
    /// with a computer, capitals aside: people are named, not numbered, when a folder is shared.
    pub fn name_is_free(&self, person: Id, name: &str) -> Result<(), Refused> {
        let held = self.people.iter().find(|p| p.id == person);
        let name = held.map_or(name, |p| p.name.as_str()).to_lowercase();
        let taken = self.people.iter().any(|p| {
            p.id != person
                && p.name.to_lowercase() == name
                && self.computers.iter().any(|c| c.person == p.id)
        });
        if taken {
            return rule("name");
        }
        Ok(())
    }

    /// Refuses a record sharing an id or a key with one the team lists or ever listed, and one no
    /// key can be wrapped to.
    fn unlisted(&self, new: &Device) -> Result<(), Refused> {
        let listed = self.computers.iter().map(|c| &c.device);
        if listed
            .chain(&self.retired)
            .chain([&self.kit])
            .any(|old| shares(old, new))
        {
            return rule("listed");
        }
        check::wrap_key(&new.wrap)
    }

    /// A computer that was ever an owner's, which may have made a folder.
    pub(super) fn owner_device(&self, device: Id) -> Option<&Device> {
        self.ever_owners.iter().find(|d| d.id == device)
    }

    fn computer(&self, device: Id) -> Option<&Computer> {
        self.computers.iter().find(|c| c.device.id == device)
    }

    fn role(&self, person: Id) -> Option<Role> {
        self.people.iter().find(|p| p.id == person).map(|p| p.role)
    }

    /// The owners: people with the role and a confirmed computer to use it from.
    pub fn owners(&self) -> usize {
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
            .chain([listing(self.kit.access, Held::Recover)])
            .chain(removed)
            .collect()
    }

    pub fn epoch(&self) -> u32 {
        self.epoch
    }

    /// Whether a computer was removed or the kit replaced after the current epoch began: until a
    /// `NewEpoch`, what is written is under a key it holds.
    pub fn left_in_epoch(&self) -> bool {
        self.left_in_epoch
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

    /// The recovery kit's computer.
    pub fn kit(&self) -> &Device {
        &self.kit
    }

    pub fn pending(&self) -> Vec<Proposal> {
        self.pending.clone()
    }
}
