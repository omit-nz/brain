//! A log judged forward: each entry opened under the key of its epoch, and taken only if the
//! state the entries before it left lets its author do it.

use brain_seal::{
    Anchor, Canonical, Clear, EpochKey, Folder, FolderOp, Held, IdentityPublic, LogKeys, Logged,
    Op, Payload, Position, Refused, Role, Sealed, SignedChanges, SignedOp, Team, TeamOp,
};
use brain_wire::Entry;

use super::SkipReason;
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
    /// One that took back every control entry from `from` on, and with them every epoch above
    /// `epoch`.
    Void {
        from: u64,
        epoch: u32,
    },
    /// A rotation this computer cannot follow, which a key a later one gives may open.
    Lost(SkipReason),
    /// Rules of a version not known here: nothing after them can be judged.
    Newer,
    Changes(SignedChanges),
    Skip(SkipReason),
    /// A folder's first entry by a signer the team log read so far does not list.
    Held,
}

/// The keys a log gives this computer and the state read so far.
pub(super) struct Replay<'a> {
    anchor: Anchor<'a>,
    keys: LogKeys,
    pub roster: Option<Roster>,
    /// The first entry opened and was refused, so this is not a log anyone goes on from.
    pub bad_start: bool,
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

/// Takes what gives keys from a run of a log's entries: the first of the two passes over it.
pub(super) fn gather<'e>(keys: &mut LogKeys, run: impl IntoIterator<Item = &'e Entry>) {
    let read: Vec<(&Entry, Vec<u8>, Payload)> = run
        .into_iter()
        .filter_map(|entry| Some((entry, entry.header_bytes(), payload(entry)?)))
        .collect();
    let logged: Vec<Logged> = read
        .iter()
        .map(|(entry, header, payload)| logged(entry, header, payload))
        .collect();
    keys.gather(&logged);
}

fn logged<'e>(entry: &Entry, header: &'e [u8], payload: &'e Payload) -> Logged<'e> {
    Logged {
        position: position(entry),
        hash: entry.hash(),
        header,
        payload,
    }
}

impl<'a> Replay<'a> {
    /// The second pass over a log, with the keys the first found in all of it.
    pub fn new(keys: LogKeys, anchor: Anchor<'a>) -> Replay<'a> {
        Replay {
            anchor,
            keys,
            roster: None,
            bad_start: false,
        }
    }

    /// The state past its first entry, which nothing judged by the anchor any more.
    pub fn judged(self) -> Replay<'static> {
        Replay {
            anchor: Anchor::Pinned([0; 32]),
            keys: self.keys,
            roster: self.roster,
            bad_start: self.bad_start,
        }
    }

    pub fn key(&self, epoch: u32) -> Option<&EpochKey> {
        self.keys.key(epoch)
    }

    /// The epochs this computer has a key of.
    pub fn epochs(&self) -> impl Iterator<Item = u32> {
        self.keys.epochs()
    }

    /// Notes an entry judged in an earlier pull, which the next one is held to.
    pub fn pass(&mut self, entry: &Entry) {
        self.keys.pass(&position(entry));
    }

    /// Judges the next entry and, where it is a control entry the state takes, applies it.
    pub fn step(&mut self, entry: &Entry) -> Step {
        self.pass(entry);
        if entry.verify().is_err() {
            return Step::Skip(SkipReason::BadSignature);
        }
        let Ok(payload) = Payload::from_bytes(&entry.payload) else {
            return Step::Skip(SkipReason::DoesNotOpen);
        };
        let header = entry.header_bytes();
        let logged = logged(entry, &header, &payload);
        let Some(opened) = self.keys.open(&logged) else {
            // Only a rotation has a back link.
            return match payload.clear.back {
                Some(_) => Step::Lost(SkipReason::DoesNotOpen),
                None => Step::Skip(SkipReason::DoesNotOpen),
            };
        };
        if !self.keys.follows(&logged, &opened) {
            return Step::Lost(SkipReason::AuthorRefused);
        }
        match &opened.sealed {
            Sealed::Op(op) => {
                let step = self.op(entry, op, &payload.clear);
                if matches!(step, Step::Control | Step::Void { .. }) {
                    self.keys.keep(&logged, opened);
                }
                step
            }
            Sealed::Changes(changes) => self.changes(entry, changes, &payload.clear),
        }
    }

    fn op(&mut self, entry: &Entry, op: &SignedOp, clear: &Clear) -> Step {
        let starts = self.roster.is_none();
        let refused = Step::Skip(SkipReason::AuthorRefused);
        if !self.authored(op, entry.author) {
            self.bad_start |= starts;
            return refused;
        }
        let (position, hash) = (position(entry), entry.hash());
        let applied = match &mut self.roster {
            Some(Roster::Team(team)) => team.apply(op, &position, clear, hash),
            Some(Roster::Folder(folder)) => folder.apply(op, &position, clear, hash),
            None => self.first(op, &position, clear, hash),
        };
        match (applied, &op.op) {
            (
                Ok(()),
                Op::Team(TeamOp::NewEpoch {
                    void_from: Some(from),
                    ..
                })
                | Op::Folder(FolderOp::NewEpoch {
                    void_from: Some(from),
                    ..
                }),
            ) => Step::Void {
                from: *from,
                epoch: clear.links().unwrap_or_default(),
            },
            (Ok(()), _) => Step::Control,
            (Err(Refused::NotYet), _) => Step::Held,
            (Err(Refused::Newer), _) => Step::Newer,
            (Err(Refused::Rule(_)), _) => {
                self.bad_start |= starts;
                refused
            }
        }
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
    /// operation. The kit holds no key that may write on the relay, so any computer brings what it
    /// signs.
    fn authored(&self, op: &SignedOp, author: [u8; 32]) -> bool {
        match &self.roster {
            None => match &op.op {
                Op::Team(TeamOp::Genesis { first, .. }) => first.access == author,
                Op::Folder(FolderOp::Create { members, .. }) => members
                    .iter()
                    .any(|m| m.device == op.by && m.access == author),
                _ => false,
            },
            Some(_) => self.is_kit(op.by) || self.listed(op.by).is_some_and(|l| l.access == author),
        }
    }

    /// Whether `device` is a kit this log has listed. Which one may sign is the state's to judge: a
    /// void goes back to one that was replaced since.
    fn is_kit(&self, device: brain_seal::Id) -> bool {
        match &self.roster {
            None => false,
            Some(Roster::Team(team)) => team.kits().iter().any(|kit| kit.id == device),
            Some(Roster::Folder(folder)) => folder.kits().any(|(kit, _)| kit == device),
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

    fn changes(&self, entry: &Entry, signed: &SignedChanges, clear: &Clear) -> Step {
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
        if folder.verify_changes(signed, &position, clear).is_err() {
            return Step::Skip(SkipReason::AuthorRefused);
        }
        Step::Changes(signed.clone())
    }

    /// Whether the state read lists this computer, or the kit these are the keys of, and has not
    /// removed it.
    pub fn lists(&self, keys: &Keys) -> bool {
        match &self.roster {
            None => false,
            Some(Roster::Team(team)) => keys
                .device_among(
                    team.computers()
                        .iter()
                        .map(|c| &c.device)
                        .chain([team.kit()])
                        .map(|d| (d.id, d.access)),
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

    /// Whether these are the keys of an owner's computer, which alone reads the access list and
    /// catches the log's epoch up to it, or of the kit, which signs what one commits.
    pub fn is_admin(&self, keys: &Keys) -> bool {
        match &self.roster {
            None => false,
            Some(Roster::Team(team)) => keys.device_in_team(team).is_some_and(|mine| {
                let person = team.computers().into_iter().find(|c| c.device.id == mine);
                let kit = mine == team.kit().id;
                kit || person.is_some_and(|c| {
                    team.people()
                        .iter()
                        .any(|p| p.id == c.person && p.role == Role::Owner)
                })
            }),
            Some(Roster::Folder(folder)) => keys.device_in_folder(folder).is_some_and(|mine| {
                folder
                    .members()
                    .iter()
                    .any(|m| m.device == mine && matches!(m.right, Held::Admin | Held::Recover))
            }),
        }
    }

    /// The key of the latest epoch this computer holds, the last one it can seal for.
    pub fn last_key(&self) -> Option<(u32, EpochKey)> {
        let epoch = self.keys.epochs().max()?;
        Some((
            epoch,
            EpochKey::from_bytes(&self.keys.key(epoch)?.to_bytes()),
        ))
    }

    /// Keeps the key of an epoch this computer is about to begin.
    pub fn began(&mut self, epoch: u32, key: EpochKey) {
        self.keys.made(epoch, key);
    }
}
