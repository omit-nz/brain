//! A log judged forward: each entry opened under the key of its epoch, and taken only if the
//! state the entries before it left lets its author do it.

use brain_seal::{
    Anchor, BackCtx, Canonical, Clear, DeviceSeed, EpochKey, Folder, FolderOp, Held,
    IdentityPublic, Logged, Op, Payload, Position, Refused, Role, Sealed, SignedChanges, SignedOp,
    Team, TeamOp, WrapPublic, log_keys, open_back_link, open_payload,
};
use brain_wire::{Entry, Id};

use super::{SkipReason, SyncError};
use crate::keys::Keys;

/// The state of one log, of either kind.
pub(crate) enum Roster {
    Team(Box<Team>),
    Folder(Box<Folder>),
}

/// One computer as a roster lists it.
struct Listed {
    device: brain_seal::Id,
    access: [u8; 32],
    identity: IdentityPublic,
}

/// What an entry turned out to be.
pub(super) enum Step {
    /// A control entry the log's state took.
    Control,
    Changes(SignedChanges),
    Skip(SkipReason),
    /// A folder's first entry by a signer the team log read so far does not list.
    Held,
}

/// The keys a log gives this computer and the state read so far.
pub(super) struct Replay<'a> {
    anchor: Anchor<'a>,
    keys: Vec<(u32, EpochKey)>,
    pub roster: Option<Roster>,
}

pub(super) fn position(entry: &Entry) -> Position {
    Position {
        org: entry.org.0,
        log: entry.log.0,
        seq: entry.seq,
        prev: entry.prev,
        epoch: entry.epoch,
    }
}

/// The payload of an entry whose signature holds.
fn payload(entry: &Entry) -> Option<Payload> {
    entry.verify().ok()?;
    Payload::from_bytes(&entry.payload).ok()
}

impl<'a> Replay<'a> {
    /// Gathers the keys of `entries`, a whole log in order as far as it holds any key. None means
    /// the log is held.
    pub fn new(
        entries: &[&Entry],
        seed: &DeviceSeed,
        org: Id,
        anchor: Anchor<'a>,
    ) -> Result<Option<Replay<'a>>, SyncError> {
        let read: Vec<(&Entry, Vec<u8>, Payload)> = entries
            .iter()
            .filter_map(|entry| Some((*entry, entry.header_bytes(), payload(entry)?)))
            .collect();
        let logged: Vec<Logged> = read
            .iter()
            .map(|(entry, header, payload)| Logged {
                position: position(entry),
                hash: entry.hash(),
                header,
                payload,
            })
            .collect();
        match log_keys(&logged, seed, org.0, &anchor) {
            Ok(keys) => Ok(Some(Replay {
                anchor,
                keys,
                roster: None,
            })),
            Err(Refused::NotYet) => Ok(None),
            Err(Refused::Rule(_)) => Err(SyncError::Forked),
        }
    }

    /// Whether this computer was ever given a key of the log.
    pub fn holds_a_key(&self) -> bool {
        !self.keys.is_empty()
    }

    pub fn key(&self, epoch: u32) -> Option<&EpochKey> {
        self.keys
            .iter()
            .find_map(|(of, key)| (*of == epoch).then_some(key))
    }

    /// Judges the next entry and, where it is a control entry the state takes, applies it.
    pub fn step(&mut self, entry: &Entry) -> Step {
        if entry.verify().is_err() {
            return Step::Skip(SkipReason::BadSignature);
        }
        let Ok(payload) = Payload::from_bytes(&entry.payload) else {
            return Step::Skip(SkipReason::DoesNotOpen);
        };
        let sealed = self
            .key(entry.epoch)
            .and_then(|key| open_payload(key, &entry.header_bytes(), &payload.sealed).ok())
            .and_then(|plain| Sealed::from_bytes(&plain).ok());
        match sealed {
            Some(Sealed::Op(op)) => self.op(entry, &op, &payload.clear),
            Some(Sealed::Changes(changes)) => self.changes(entry, changes, &payload.clear),
            None => Step::Skip(SkipReason::DoesNotOpen),
        }
    }

    fn op(&mut self, entry: &Entry, op: &SignedOp, clear: &Clear) -> Step {
        if !self.authored(op, entry.author) || !self.links(entry, op, clear) {
            return Step::Skip(SkipReason::AuthorRefused);
        }
        let (position, hash) = (position(entry), entry.hash());
        let applied = match &mut self.roster {
            Some(Roster::Team(team)) => team.apply(op, &position, clear, hash),
            Some(Roster::Folder(folder)) => folder.apply(op, &position, clear, hash),
            None => self.first(op, &position, clear, hash),
        };
        match applied {
            Ok(()) => Step::Control,
            Err(Refused::NotYet) => Step::Held,
            Err(Refused::Rule(_)) => Step::Skip(SkipReason::AuthorRefused),
        }
    }

    /// Whether a `NewEpoch`'s back link opens to the key held for the epoch before it. The state
    /// takes no view of keys, so this is judged here, as `log_keys` judges it.
    fn links(&self, entry: &Entry, op: &SignedOp, clear: &Clear) -> bool {
        let rotates = matches!(
            op.op,
            Op::Team(TeamOp::NewEpoch { .. }) | Op::Folder(FolderOp::NewEpoch { .. })
        );
        let held = self.epoch().and_then(|from| Some((from, self.key(from)?)));
        let (true, Some((from, old))) = (rotates, held) else {
            return true;
        };
        let ctx = BackCtx {
            org: entry.org.0,
            log: entry.log.0,
            epoch: entry.epoch,
        };
        let opened = self
            .key(entry.epoch)
            .zip(clear.back.as_deref())
            .and_then(|(new, link)| open_back_link(new, &ctx, link).ok());
        opened.is_some_and(|(of, key)| of == from && key.to_bytes() == old.to_bytes())
    }

    fn first(
        &mut self,
        op: &SignedOp,
        position: &Position,
        clear: &Clear,
        hash: [u8; 32],
    ) -> Result<(), Refused> {
        let roster = if position.log == position.org {
            Roster::Team(Box::new(Team::from_genesis(op, position, clear, hash)?))
        } else {
            Roster::Folder(Box::new(Folder::create(
                op,
                position,
                clear,
                hash,
                &self.anchor,
            )?))
        };
        self.roster = Some(roster);
        Ok(())
    }

    /// Whether the access key that signed the entry is the one of the computer that signed the
    /// operation. An `Approve` the recovery kit signed is committed by a current owner's computer.
    fn authored(&self, op: &SignedOp, author: [u8; 32]) -> bool {
        match &self.roster {
            None => match &op.op {
                Op::Team(TeamOp::Genesis { first, .. }) => first.access == author,
                Op::Folder(FolderOp::Create { members, .. }) => members
                    .iter()
                    .any(|m| m.device == op.by && m.access == author),
                _ => false,
            },
            Some(Roster::Team(team))
                if op.by == team.kit().id && matches!(op.op, Op::Team(TeamOp::Approve { .. })) =>
            {
                let owners: Vec<_> = team
                    .people()
                    .into_iter()
                    .filter(|p| p.role == Role::Owner)
                    .map(|p| p.id)
                    .collect();
                team.computers()
                    .iter()
                    .any(|c| owners.contains(&c.person) && c.device.access == author)
            }
            Some(_) => self.listed(op.by).is_some_and(|l| l.access == author),
        }
    }

    fn listed(&self, device: brain_seal::Id) -> Option<Listed> {
        self.all_listed().into_iter().find(|l| l.device == device)
    }

    fn all_listed(&self) -> Vec<Listed> {
        match &self.roster {
            None => Vec::new(),
            Some(Roster::Team(team)) => team
                .computers()
                .into_iter()
                .map(|c| c.device)
                .chain([team.kit().clone()])
                .map(|d| Listed {
                    device: d.id,
                    access: d.access,
                    identity: d.identity,
                })
                .collect(),
            Some(Roster::Folder(folder)) => folder
                .members()
                .into_iter()
                .map(|m| Listed {
                    device: m.device,
                    access: m.access,
                    identity: m.identity,
                })
                .collect(),
        }
    }

    fn changes(&mut self, entry: &Entry, signed: SignedChanges, clear: &Clear) -> Step {
        // The team log holds no file.
        let Some(Roster::Folder(folder)) = &self.roster else {
            return Step::Skip(SkipReason::AuthorRefused);
        };
        let Some(signer) = self.listed(signed.changes.device) else {
            return Step::Skip(SkipReason::UnknownSigner);
        };
        let position = position(entry);
        if signer.access != entry.author || entry.epoch != folder.epoch() {
            return Step::Skip(SkipReason::AuthorRefused);
        }
        if signed.verify(&signer.identity, &position, clear).is_err() {
            return Step::Skip(SkipReason::BadSignature);
        }
        if folder.verify_changes(&signed, &position, clear).is_err() {
            return Step::Skip(SkipReason::AuthorRefused);
        }
        Step::Changes(signed)
    }

    /// Whether the state read lists this computer and has not removed it.
    pub fn lists(&self, keys: &Keys) -> bool {
        match &self.roster {
            None => false,
            Some(Roster::Team(team)) => keys
                .device_among(
                    team.computers()
                        .into_iter()
                        .map(|c| (c.device.id, c.device.access)),
                )
                .is_some(),
            Some(Roster::Folder(folder)) => keys
                .device_among(
                    folder
                        .members()
                        .into_iter()
                        .filter(|m| !matches!(m.right, Held::Removed { .. }))
                        .map(|m| (m.device, m.access)),
                )
                .is_some(),
        }
    }

    pub fn epoch(&self) -> Option<u32> {
        match &self.roster {
            None => None,
            Some(Roster::Team(team)) => Some(team.epoch()),
            Some(Roster::Folder(folder)) => Some(folder.epoch()),
        }
    }

    /// Whether this computer is an owner's, which alone reads the access list and catches the
    /// log's epoch up to it.
    pub fn is_admin(&self, keys: &Keys) -> bool {
        match &self.roster {
            None => false,
            Some(Roster::Team(team)) => keys.device_in_team(team).is_some_and(|mine| {
                let person = team.computers().into_iter().find(|c| c.device.id == mine);
                person.is_some_and(|c| {
                    team.people()
                        .iter()
                        .any(|p| p.id == c.person && p.role == Role::Owner)
                })
            }),
            Some(Roster::Folder(folder)) => keys.device_in_folder(folder).is_some_and(|mine| {
                folder
                    .members()
                    .iter()
                    .any(|m| m.device == mine && m.right == Held::Admin)
            }),
        }
    }

    /// Who a new epoch's key is wrapped to: every computer the state lists, and the recovery kit.
    pub fn recipients(&self) -> Vec<WrapPublic> {
        match &self.roster {
            None => Vec::new(),
            Some(Roster::Team(team)) => team
                .computers()
                .into_iter()
                .map(|c| c.device.wrap)
                .chain([team.kit().wrap.clone()])
                .collect(),
            Some(Roster::Folder(folder)) => folder
                .members()
                .into_iter()
                .filter(|m| !matches!(m.right, Held::Removed { .. }))
                .map(|m| m.wrap)
                .collect(),
        }
    }

    /// The key of the latest epoch this computer holds, the last one it can seal for.
    pub fn last_key(&self) -> Option<(u32, EpochKey)> {
        let (epoch, key) = self.keys.iter().max_by_key(|(epoch, _)| *epoch)?;
        Some((*epoch, EpochKey::from_bytes(&key.to_bytes())))
    }

    /// Keeps the key of an epoch this computer just began.
    pub fn began(&mut self, epoch: u32, key: EpochKey) {
        self.keys.push((epoch, key));
    }
}
