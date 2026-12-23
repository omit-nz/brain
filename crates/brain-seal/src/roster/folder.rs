//! The state of a folder log: who is listed, with what right, and the epoch. One `apply` per
//! entry, in log order.

use std::sync::Arc;

use crate::roster::check::{self, Last, Taken, rule};
use crate::roster::{Added, FolderOp, Held, Listing, Member, Op, Team};
use crate::{Clear, Id, IdentityPublic, Position, Refused, SignedChanges, SignedOp};

/// The most members a `Create` lists: each is about 4.5 KB of its entry, record and wrap, and the
/// relay takes no entry over 524288 bytes. The rest are granted one an entry.
const MOST_CREATED: usize = 100;

/// The most computers a folder lists at once. A `NewEpoch` wraps to each in one entry, 1173 bytes
/// a wrap, so past this the folder could no longer rotate and a `Revoke` would shut no one out.
pub const MOST_LISTED: usize = 400;

/// What a folder log's first entry is judged against.
pub enum Anchor<'a> {
    /// The team log, whose owners' computers may make a folder. A signer it does not list yet
    /// holds the entry (`NotYet`).
    Team(&'a Team),
    /// A partner holds no team log and trusts the folder's first entry by its hash.
    Pinned([u8; 32]),
}

/// The folder log's state.
#[derive(Debug, Clone)]
pub struct Folder {
    org: Id,
    log: Id,
    name: String,
    epoch: u32,
    /// The entry that began `epoch`: the `Create`, or the last `NewEpoch`.
    epoch_seq: u64,
    last: Last,
    /// Every computer the log has listed, the revoked ones as `Held::Removed`.
    members: Vec<Member>,
    /// Every operation this state is made of, from the `Create`.
    taken: Arc<Vec<Taken<FolderOp>>>,
}

/// Whether two records share an id or a key.
fn shares(a: &Member, b: &Member) -> bool {
    a.device == b.device || a.identity == b.identity || a.wrap == b.wrap || a.access == b.access
}

fn is_listed(member: &Member) -> bool {
    !matches!(member.right, Held::Removed { .. })
}

/// The signer of a `Create`: the identity the team log knows, or behind a pin the one it lists.
/// The log must list that computer as an admin, with the keys the team has for it.
fn creator<'a>(
    by: Id,
    listed: Option<&'a Member>,
    hash: [u8; 32],
    anchor: &'a Anchor,
) -> Result<(&'a IdentityPublic, bool), Refused> {
    let admin = listed.filter(|m| m.right == Held::Admin);
    match anchor {
        // A computer the reader does not see as an owner's may have been made one since, so it
        // holds the log rather than being refused: no reader skips what another takes.
        Anchor::Team(team) => match team.owner_device(by) {
            Some(known) => {
                let same = admin.is_some_and(|m| {
                    (&m.identity, &m.wrap, m.access) == (&known.identity, &known.wrap, known.access)
                });
                Ok((&known.identity, same))
            }
            None => Err(Refused::NotYet),
        },
        Anchor::Pinned(pin) if *pin != hash => rule("pinned"),
        Anchor::Pinned(_) => match listed {
            Some(member) => Ok((&member.identity, admin.is_some())),
            None => rule("creator"),
        },
    }
}

/// Who a folder is made with: one kit, which has no end, and which the team has held. A partner
/// holds no team log and takes the kit with the rest.
fn one_kit(members: &[Member], anchor: &Anchor) -> Result<(), Refused> {
    let mut kits = members.iter().filter(|m| m.right == Held::Recover);
    let (Some(kit), None) = (kits.next(), kits.next()) else {
        return rule("recovery key");
    };
    if kit.not_after.is_some() {
        return rule("recovery key");
    }
    match anchor {
        Anchor::Team(team) if !team.held_kit(kit) => Err(Refused::NotYet),
        _ => Ok(()),
    }
}

impl Folder {
    /// The state after a log's first entry, which must be a `Create` at epoch 1.
    pub fn create(
        op: &SignedOp,
        position: &Position,
        clear: &Clear,
        hash: [u8; 32],
        anchor: &Anchor,
    ) -> Result<Folder, Refused> {
        let Op::Folder(create @ FolderOp::Create { members, .. }) = &op.op else {
            return rule("kind");
        };
        let another_team = matches!(anchor, Anchor::Team(team) if team.org() != position.org);
        let start = (position.seq, position.prev) == (1, [0; 32]);
        if position.log == position.org || another_team || !start {
            return rule("position");
        }
        let listed = members.iter().find(|m| m.device == op.by);
        let (identity, as_known) = creator(op.by, listed, hash, anchor)?;
        op.verify(identity, position, clear)?;
        if !as_known {
            return rule("creator");
        }
        check::epoch(1, None, position, clear)?;
        if members.len() > MOST_CREATED {
            return rule("full");
        }
        check::wraps(clear, members.len())?;
        one_kit(members, anchor)?;
        for (at, member) in members.iter().enumerate() {
            check::wrap_key(&member.wrap)?;
            if !is_listed(member) {
                return rule("right");
            }
            if members[..at].iter().any(|other| shares(other, member)) {
                return rule("listed");
            }
        }
        let taken = Taken {
            op: create.clone(),
            by: op.by,
            at: Last {
                seq: position.seq,
                hash,
            },
        };
        let mut folder = Folder::begin(position.org, position.log, &taken)?;
        folder.taken = Arc::new(vec![taken]);
        Ok(folder)
    }

    /// The state a `Create` that was judged makes.
    fn begin(org: Id, log: Id, create: &Taken<FolderOp>) -> Result<Folder, Refused> {
        let FolderOp::Create { name, members } = &create.op else {
            return rule("kind");
        };
        Ok(Folder {
            org,
            log,
            name: name.clone(),
            epoch: 1,
            epoch_seq: create.at.seq,
            last: create.at,
            members: members.clone(),
            taken: Arc::default(),
        })
    }

    /// Takes the next entry in log order, or says why not and changes nothing. It takes no view of
    /// the team log, so every reader judges one folder log alike. A voiding `NewEpoch` is judged as
    /// `Team::apply` judges one.
    pub fn apply(
        &mut self,
        op: &SignedOp,
        position: &Position,
        clear: &Clear,
        hash: [u8; 32],
    ) -> Result<(), Refused> {
        let Op::Folder(folder_op) = &op.op else {
            return rule("kind");
        };
        self.last.precedes(position, self.org, self.log)?;
        let mut next = match folder_op {
            FolderOp::NewEpoch {
                void_from: Some(from),
                ..
            } => {
                let kept = check::before(&self.taken, *from, position)?;
                check::void_by_kit(op, self.kits(), position, clear)?;
                self.again(kept)?
            }
            _ => self.clone(),
        };
        let signer = next.member(op.by)?;
        op.verify(&signer.identity, position, clear)?;
        match (signer.right, folder_op) {
            (_, FolderOp::Create { .. }) => return rule("genesis"),
            (Held::Admin, _) => {}
            (Held::Recover, FolderOp::Grant { .. } | FolderOp::NewEpoch { .. }) => {}
            (Held::Recover, _) => return rule("recovery key"),
            _ => return rule("not an admin"),
        }
        let kit = next.kit()?;
        let kit = (kit.device, &kit.identity);
        check::approved(op, next.needs_kit(folder_op), kit, position, clear)?;
        let starts = match folder_op {
            FolderOp::NewEpoch { epoch, .. } => Some(*epoch),
            _ => None,
        };
        check::epoch(next.epoch, starts, position, clear)?;

        // Checked whole on a copy, so a refused entry changes nothing.
        let taken = Taken {
            op: folder_op.clone(),
            by: op.by,
            at: Last {
                seq: position.seq,
                hash,
            },
        };
        let recipients = next.take(&taken)?;
        check::wraps(clear, recipients)?;
        *self = next;
        Arc::make_mut(&mut self.taken).push(taken);
        Ok(())
    }

    /// The state `log`, the first of what this one took, leads to.
    fn again(&self, log: &[Taken<FolderOp>]) -> Result<Folder, Refused> {
        let Some((create, rest)) = log.split_first() else {
            return rule("void");
        };
        let mut folder = Folder::begin(self.org, self.log, create)?;
        for taken in rest {
            folder.take(taken)?;
        }
        folder.taken = Arc::new(log.to_vec());
        Ok(folder)
    }

    /// Whether `op` could shut an owner out, which takes the kit too.
    pub fn needs_kit(&self, op: &FolderOp) -> bool {
        let is_admin = |device: Id| {
            let held = self.member(device);
            held.is_ok_and(|m| m.right == Held::Admin)
        };
        match op {
            FolderOp::Revoke { device } => is_admin(*device),
            FolderOp::Grant { member } => {
                let lowers = member.right != Held::Admin || member.not_after.is_some();
                member.right == Held::Recover || lowers && is_admin(member.device)
            }
            FolderOp::NewEpoch { void_from, .. } => void_from.is_some(),
            FolderOp::Create { .. } => false,
        }
    }

    /// Writes an authorised operation into the state and says how many new recipients it has.
    fn take(&mut self, taken: &Taken<FolderOp>) -> Result<usize, Refused> {
        let kit = self.kit()?.device;
        let recipients = match &taken.op {
            FolderOp::Grant { member } => {
                if member.device == kit {
                    return rule("recovery key");
                }
                let recipients = self.grant(member, taken.by == kit)?;
                if member.right == Held::Recover {
                    self.revoke(kit, taken.at.seq)?;
                }
                recipients
            }
            FolderOp::Revoke { device } if *device == kit => return rule("recovery key"),
            FolderOp::Revoke { device } => {
                self.revoke(*device, taken.at.seq)?;
                0
            }
            FolderOp::NewEpoch { epoch, .. } => {
                self.epoch = *epoch;
                self.epoch_seq = taken.at.seq;
                self.members.iter().filter(|m| is_listed(m)).count()
            }
            FolderOp::Create { .. } => return rule("genesis"),
        };
        self.last = taken.at;
        Ok(recipients)
    }

    fn revoke(&mut self, device: Id, until_seq: u64) -> Result<(), Refused> {
        let found = self.members.iter_mut().find(|m| m.device == device);
        let Some(member) = found.filter(|m| is_listed(m)) else {
            return rule("unknown computer");
        };
        member.right = Held::Removed { until_seq };
        member.not_after = None;
        Ok(())
    }

    /// Lists a computer, or replaces the right of one listed. Its keys are the ones it was first
    /// listed with, and only a computer with no key of the log's gets a wrap. One the recovery kit
    /// grants is never one too many.
    fn grant(&mut self, member: &Member, by_kit: bool) -> Result<usize, Refused> {
        if !is_listed(member) {
            return rule("right");
        }
        check::wrap_key(&member.wrap)?;
        let at = self.members.iter().position(|m| m.device == member.device);
        let others = self
            .members
            .iter()
            .enumerate()
            .filter(|(i, _)| Some(*i) != at);
        if others.into_iter().any(|(_, other)| shares(other, member)) {
            return rule("listed");
        }
        let new = !at.is_some_and(|at| is_listed(&self.members[at]));
        // A kit is a key of its own, never a computer's too, and has no end.
        if member.right == Held::Recover && (!new || member.not_after.is_some()) {
            return rule("recovery key");
        }
        if new && !by_kit && self.members.iter().filter(|m| is_listed(m)).count() >= MOST_LISTED {
            return rule("full");
        }
        let Some(at) = at else {
            self.members.push(member.clone());
            return Ok(1);
        };
        let held = &self.members[at];
        if (&held.identity, &held.wrap, held.access)
            != (&member.identity, &member.wrap, member.access)
        {
            return rule("listed");
        }
        let recipients = usize::from(!is_listed(held));
        self.members[at] = member.clone();
        Ok(recipients)
    }

    /// The one `Recover` member, the only one that approves here.
    fn kit(&self) -> Result<&Member, Refused> {
        let kit = self.members.iter().find(|m| m.right == Held::Recover);
        kit.map_or_else(|| rule("recovery key"), Ok)
    }

    /// Every computer the log has listed, a kit not among them, as the entry that last let it in
    /// did: a change of its right lets no one in.
    pub fn added(&self) -> Vec<Added> {
        let mut added: Vec<Added> = Vec::new();
        let mut out: Vec<Id> = Vec::new();
        for taken in self.taken.iter() {
            let members = match &taken.op {
                FolderOp::Create { members, .. } => &members[..],
                FolderOp::Grant { member } => std::slice::from_ref(member),
                FolderOp::Revoke { device } => {
                    out.push(*device);
                    continue;
                }
                FolderOp::NewEpoch { .. } => continue,
            };
            for member in members.iter().filter(|m| m.right != Held::Recover) {
                let known = added.iter().any(|a| a.device == member.device);
                if known && !out.contains(&member.device) {
                    continue;
                }
                out.retain(|device| *device != member.device);
                added.retain(|a| a.device != member.device);
                added.push(Added {
                    by: taken.by,
                    seq: taken.at.seq,
                    device: member.device,
                    computer: member.computer.clone(),
                    person: None,
                });
            }
        }
        added
    }

    /// Every kit the log has listed.
    pub fn kits(&self) -> impl Iterator<Item = (Id, &IdentityPublic)> {
        let granted = self.taken.iter().flat_map(|taken| match &taken.op {
            FolderOp::Create { members, .. } => &members[..],
            FolderOp::Grant { member } => std::slice::from_ref(member),
            FolderOp::Revoke { .. } | FolderOp::NewEpoch { .. } => &[],
        });
        granted
            .filter(|m| m.right == Held::Recover)
            .map(|m| (m.device, &m.identity))
    }

    /// The listed member `device`, a revoked one not among them.
    fn member(&self, device: Id) -> Result<&Member, Refused> {
        let found = self.members.iter().find(|m| m.device == device);
        match found.filter(|m| is_listed(m)) {
            Some(member) => Ok(member),
            None => rule("unlisted"),
        }
    }

    /// The keys the relay should list on this log, as the state leaves them.
    pub fn access_list(&self) -> Vec<Listing> {
        let listing = |m: &Member| Listing {
            key: m.access,
            right: m.right,
            not_after: m.not_after,
        };
        self.members.iter().map(listing).collect()
    }

    pub fn epoch(&self) -> u32 {
        self.epoch
    }

    /// Whether a computer was revoked after the current epoch began: until a `NewEpoch`, what is
    /// written is under a key the revoked computer holds.
    pub fn revoked_in_epoch(&self) -> bool {
        self.members.iter().any(|m| match m.right {
            Held::Removed { until_seq } => until_seq > self.epoch_seq,
            _ => false,
        })
    }

    /// The id of the folder's log, which its `Create` entry sits in.
    pub fn log(&self) -> Id {
        self.log
    }

    /// The name the `Create` gave the folder.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Every computer the log has listed, with the right it holds now.
    pub fn members(&self) -> Vec<Member> {
        self.members.clone()
    }

    /// Holds only if the computer that signed `changes` may write in this state. A batch of none
    /// or of more than 200 changes is refused whoever signed it.
    pub fn verify_changes(
        &self,
        changes: &SignedChanges,
        position: &Position,
        clear: &Clear,
    ) -> Result<(), Refused> {
        if !changes.changes.is_sized() {
            return Err(Refused::Rule("changes count"));
        }
        self.last.precedes(position, self.org, self.log)?;
        check::epoch(self.epoch, None, position, clear)?;
        check::wraps(clear, 0)?;
        let signer = self.member(changes.changes.device)?;
        if !matches!(signer.right, Held::Write | Held::Admin) {
            return rule("not a writer");
        }
        changes.verify(&signer.identity, position, clear)?;
        Ok(())
    }
}
