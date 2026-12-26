//! The state of a folder log: who is listed, with what right, and the epoch. One `apply` per
//! entry, in log order.

use crate::roster::check::{self, Last, rule};
use crate::roster::team::KIT_PLACES;
use crate::roster::{FolderOp, Held, Listing, Member, Op, Team};
use crate::{Clear, Id, IdentityPublic, Position, Refused, SignedChanges, SignedOp};

/// The most members a `Create` lists: each is about 4.5 KB of its entry, record and wrap, and the
/// relay takes no entry over 524288 bytes. The rest are granted one an entry.
pub const MOST_CREATED: usize = 100;

/// The most computers a folder lists at once, but for the `KIT_PLACES`. A `NewEpoch` wraps to each
/// in one entry, 1173 bytes a wrap, so past both the folder could no longer rotate and a `Revoke`
/// would shut no one out.
const MOST_LISTED: usize = 400;

/// The latest end date a relay holds: a list with a later one it refuses whole.
const MOST_END: u64 = (1 << 53) - 1;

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
}

/// Whether two records share an id or a key.
fn shares(a: &Member, b: &Member) -> bool {
    a.device == b.device || a.identity == b.identity || a.wrap == b.wrap || a.access == b.access
}

fn is_listed(member: &Member) -> bool {
    !matches!(member.right, Held::Removed { .. })
}

/// Refuses a record no entry may list: a removal, a recovery key with an end date, which would
/// leave the folder without one and no entry to say so, an end date past `MOST_END`, and one no
/// key can be wrapped to.
fn listable(member: &Member) -> Result<(), Refused> {
    let most = match member.right {
        Held::Recover => None,
        _ => Some(MOST_END),
    };
    if !is_listed(member) || member.not_after > most {
        return rule("right");
    }
    check::wrap_key(&member.wrap)
}

/// An admin with no end date: once the last one ended nobody could change the folder, and the relay
/// takes no list without one.
fn stays_admin(member: &Member) -> bool {
    member.right == Held::Admin && member.not_after.is_none()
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

impl Folder {
    /// The state after a log's first entry, which must be a `Create` at epoch 1.
    pub fn create(
        op: &SignedOp,
        position: &Position,
        clear: &Clear,
        hash: [u8; 32],
        author: [u8; 32],
        anchor: &Anchor,
    ) -> Result<Folder, Refused> {
        let Op::Folder(FolderOp::Create { name, members }) = &op.op else {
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
        if !listed.is_some_and(|m| m.access == author) {
            return rule("author");
        }
        check::epoch(1, None, position, clear)?;
        if members.len() > MOST_CREATED {
            return rule("full");
        }
        check::wraps(clear, members.len())?;
        for (at, member) in members.iter().enumerate() {
            listable(member)?;
            if members[..at].iter().any(|other| shares(other, member)) {
                return rule("listed");
            }
        }
        if !members.iter().any(stays_admin) {
            return rule("last admin");
        }
        Ok(Folder {
            org: position.org,
            log: position.log,
            name: name.clone(),
            epoch: 1,
            epoch_seq: position.seq,
            last: Last {
                seq: position.seq,
                hash,
            },
            members: members.clone(),
        })
    }

    /// Takes the next entry in log order, or says why not and changes nothing. It takes no view of
    /// the team log, so every reader judges one folder log alike. `author` is the access key that
    /// signed the entry, which the operation's own signature does not cover.
    pub fn apply(
        &mut self,
        op: &SignedOp,
        position: &Position,
        clear: &Clear,
        hash: [u8; 32],
        author: [u8; 32],
    ) -> Result<(), Refused> {
        let Op::Folder(folder_op) = &op.op else {
            return rule("kind");
        };
        self.last.precedes(position, self.org, self.log)?;
        let signer = self.member(op.by)?;
        op.verify(&signer.identity, position, clear)?;
        if signer.access != author {
            return rule("author");
        }
        match (signer.right, folder_op) {
            (_, FolderOp::Create { .. }) => return rule("genesis"),
            (Held::Admin, _) => {}
            (Held::Recover, FolderOp::Grant { .. } | FolderOp::NewEpoch { .. }) => {}
            (Held::Recover, _) => return rule("recovery key"),
            _ => return rule("not an admin"),
        }
        let starts = match folder_op {
            FolderOp::NewEpoch { epoch } => Some(*epoch),
            _ => None,
        };
        check::epoch(self.epoch, starts, position, clear)?;

        // Checked whole on a copy, so a refused entry changes nothing.
        let mut next = self.clone();
        let recipients = next.take(signer.right, folder_op, position.seq)?;
        check::wraps(clear, recipients)?;
        if self.has_kit() && !next.has_kit() {
            return rule("recovery key");
        }
        if !next.members.iter().any(stays_admin) {
            return rule("last admin");
        }
        next.last = Last {
            seq: position.seq,
            hash,
        };
        *self = next;
        Ok(())
    }

    /// Writes an authorised operation into the state and says how many new recipients it has.
    fn take(&mut self, by: Held, op: &FolderOp, seq: u64) -> Result<usize, Refused> {
        match op {
            FolderOp::Grant { member } => self.grant(by, member),
            FolderOp::Revoke { device } => {
                let found = self.members.iter_mut().find(|m| m.device == *device);
                let Some(member) = found.filter(|m| is_listed(m)) else {
                    return rule("unknown computer");
                };
                member.right = Held::Removed { until_seq: seq };
                member.not_after = None;
                Ok(0)
            }
            FolderOp::NewEpoch { epoch } => {
                self.epoch = *epoch;
                self.epoch_seq = seq;
                Ok(self.members.iter().filter(|m| is_listed(m)).count())
            }
            FolderOp::Create { .. } => rule("genesis"),
        }
    }

    /// Lists a computer, or replaces the right of one listed. Its keys are the ones it was first
    /// listed with, and only a computer with no key of the log's gets a wrap. What a recovery key
    /// lists, and a recovery key itself, has the `KIT_PLACES` too.
    fn grant(&mut self, by: Held, member: &Member) -> Result<usize, Refused> {
        listable(member)?;
        let at = self.members.iter().position(|m| m.device == member.device);
        let others = self
            .members
            .iter()
            .enumerate()
            .filter(|(i, _)| Some(*i) != at);
        if others.into_iter().any(|(_, other)| shares(other, member)) {
            return rule("listed");
        }
        let recovers = |right| right == Held::Recover;
        // A recovery key an admin makes a computer takes a computer's place.
        let keeps = |m: &Member| is_listed(m) && (!recovers(m.right) || recovers(member.right));
        let takes = !at.is_some_and(|at| keeps(&self.members[at]));
        let kits = if recovers(by) || recovers(member.right) {
            KIT_PLACES
        } else {
            0
        };
        let beside = self
            .members
            .iter()
            .filter(|m| is_listed(m) && m.device != member.device);
        if takes && beside.count() >= MOST_LISTED + kits {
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

    /// Whether a `Grant` of `member` fits the folder: a key it ever listed under another id can
    /// never be listed again, and a full folder lists no one new.
    pub fn can_list(&self, member: &Member) -> bool {
        self.clone().grant(Held::Admin, member).is_ok()
    }

    fn has_kit(&self) -> bool {
        self.members.iter().any(|m| m.right == Held::Recover)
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
    pub fn left_in_epoch(&self) -> bool {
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
    /// or of more than 200 changes is refused whoever signed it. `author` is the access key that
    /// signed the entry, as in `apply`.
    pub fn verify_changes(
        &self,
        changes: &SignedChanges,
        position: &Position,
        clear: &Clear,
        author: [u8; 32],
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
        if signer.access != author {
            return rule("author");
        }
        Ok(())
    }
}
