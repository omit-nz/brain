//! A log judged forward: each entry opened under the key of its epoch, and taken only if the
//! state the entries before it left lets its author do it.

use brain_seal::{
    Anchor, BackCtx, Canonical, Clear, DeviceSeed, EpochKey, Folder, FolderOp, Held,
    IdentityPublic, Logged, Op, Payload, Person, Position, Refused, Role, Sealed, SignedChanges,
    SignedOp, Team, TeamOp, log_keys, open_back_link, open_payload,
};
use brain_wire::{Entry, Head, Id};

use super::recipients::{is_listed, let_go};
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
pub(crate) enum Step {
    /// A control entry the log's state took.
    Control,
    Changes(SignedChanges),
    Skip(SkipReason),
    /// A folder's first entry by a signer the team log read so far does not list.
    Held,
}

/// Who let one computer into a folder.
#[derive(Clone, Copy)]
pub(crate) struct ListedBy {
    pub device: brain_seal::Id,
    /// The entry it has been listed since. One revoked and granted again has a new one.
    pub since: u64,
    /// The access key that sent the entry which lists it so. None where that says nothing of who
    /// let it in: the owner pass, made unasked, grants each owner's computer as an admin.
    pub by: Option<[u8; 32]>,
}

/// The keys a log gives this computer and the state read so far.
pub(crate) struct Replay<'a> {
    anchor: Anchor<'a>,
    keys: Vec<(u32, EpochKey)>,
    pub roster: Option<Roster>,
    /// The last entry a computer the log lists has signed, whatever became of what it holds. Its
    /// signature is over every entry before it; one after it nobody of the log vouches for.
    pub vouched: Option<Head>,
    /// Who listed each computer of a folder. A `Grant` counts that lists one anew, or again just as
    /// it was; one that only changes a right says nothing of who let the computer in.
    pub listed_by: Vec<ListedBy>,
}

pub(crate) fn position(entry: &Entry) -> Position {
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
    /// the log is held. An entry that lists blobs is no operation, so its wraps are not tried.
    pub fn new(
        entries: &[&Entry],
        seed: &DeviceSeed,
        org: Id,
        anchor: Anchor<'a>,
    ) -> Result<Option<Replay<'a>>, SyncError> {
        // Asked of the entry as served: one that does not read is no sign of a log never given.
        let first = entries.first().map(|entry| entry.hash());
        if let (Anchor::Pinned(pin), Some(first)) = (&anchor, first)
            && first != *pin
        {
            return Err(SyncError::Forked);
        }
        let read: Vec<(&Entry, Vec<u8>, Payload)> = entries
            .iter()
            .filter(|entry| entry.blobs.is_empty())
            .filter_map(|entry| Some((*entry, entry.header_bytes(), payload(entry)?)))
            .collect();
        let logged: Vec<Logged> = read
            .iter()
            .map(|(entry, header, payload)| Logged {
                position: position(entry),
                hash: entry.hash(),
                author: entry.author,
                header,
                payload,
            })
            .collect();
        match log_keys(&logged, seed, org.0, &anchor) {
            Ok(keys) => Ok(Some(Replay {
                anchor,
                keys,
                roster: None,
                vouched: None,
                listed_by: Vec::new(),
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
        let listed = self.vouches(entry.author);
        let step = self.opened(entry);
        if listed || matches!(step, Step::Control) {
            self.vouched = Some(Head {
                seq: entry.seq,
                hash: entry.hash(),
            });
        }
        step
    }

    fn opened(&mut self, entry: &Entry) -> Step {
        let Ok(payload) = Payload::from_bytes(&entry.payload) else {
            return Step::Skip(SkipReason::DoesNotOpen);
        };
        let sealed = self
            .key(entry.epoch)
            .and_then(|key| open_payload(key, &entry.header_bytes(), &payload.sealed).ok())
            .and_then(|plain| Sealed::from_bytes(&plain).ok());
        match sealed {
            Some(Sealed::Op(_)) if !entry.blobs.is_empty() => Step::Skip(SkipReason::AuthorRefused),
            Some(Sealed::Op(op)) => self.op(entry, &op, &payload.clear),
            Some(Sealed::Changes(changes)) => self.changes(entry, changes, &payload.clear),
            None => Step::Skip(SkipReason::DoesNotOpen),
        }
    }

    fn op(&mut self, entry: &Entry, op: &SignedOp, clear: &Clear) -> Step {
        if !self.links(entry, op, clear) {
            return Step::Skip(SkipReason::AuthorRefused);
        }
        let (position, hash, author) = (position(entry), entry.hash(), entry.author);
        let lists = self.lists_whom(op, entry);
        let applied = match &mut self.roster {
            Some(Roster::Team(team)) => team.apply(op, &position, clear, hash, author),
            Some(Roster::Folder(folder)) => folder.apply(op, &position, clear, hash, author),
            None => self.first(op, &position, clear, hash, author),
        };
        match applied {
            Ok(()) => {
                let again = |held: &ListedBy| lists.iter().any(|l| l.device == held.device);
                self.listed_by.retain(|held| !again(held));
                self.listed_by.extend(lists);
                Step::Control
            }
            Err(Refused::NotYet) => Step::Held,
            Err(Refused::Rule(_)) => Step::Skip(SkipReason::AuthorRefused),
        }
    }

    /// The computers `op`, which `entry` holds, lists in a folder, as `listed_by` counts them.
    fn lists_whom(&self, op: &SignedOp, entry: &Entry) -> Vec<ListedBy> {
        let anew = |device, by| ListedBy {
            device,
            since: entry.seq,
            by,
        };
        match &op.op {
            Op::Folder(FolderOp::Create { members, .. }) => {
                let by = Some(entry.author);
                members.iter().map(|m| anew(m.device, by)).collect()
            }
            Op::Folder(FolderOp::Grant { member }) => {
                let Some(Roster::Folder(folder)) = &self.roster else {
                    return Vec::new();
                };
                let members = folder.members();
                let held = members.iter().find(|m| m.device == member.device);
                let by = (member.right != Held::Admin).then_some(entry.author);
                match held.filter(|m| is_listed(m.right)) {
                    None => vec![anew(member.device, by)],
                    Some(held) if held == member => {
                        let listed = self.listed_by.iter().find(|l| l.device == member.device);
                        listed.map(|l| ListedBy { by, ..*l }).into_iter().collect()
                    }
                    Some(_) => Vec::new(),
                }
            }
            _ => Vec::new(),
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
        author: [u8; 32],
    ) -> Result<(), Refused> {
        let roster = if position.log == position.org {
            Roster::Team(Box::new(Team::from_genesis(
                op, position, clear, hash, author,
            )?))
        } else {
            Roster::Folder(Box::new(Folder::create(
                op,
                position,
                clear,
                hash,
                author,
                &self.anchor,
            )?))
        };
        self.roster = Some(roster);
        Ok(())
    }

    /// Whether `author` is the access key of a computer the state lists and has not removed.
    fn vouches(&self, author: [u8; 32]) -> bool {
        match &self.roster {
            Some(Roster::Folder(folder)) => folder
                .members()
                .iter()
                .any(|m| m.access == author && is_listed(m.right)),
            _ => self.all_listed().iter().any(|l| l.access == author),
        }
    }

    /// Whether the folder still lists `device`, which `team` has let go.
    pub fn lists_let_go(&self, team: Option<&Team>, device: brain_seal::Id) -> bool {
        let (Some(Roster::Folder(folder)), Some(team)) = (&self.roster, team) else {
            return false;
        };
        let_go(team, device)
            && folder
                .members()
                .iter()
                .any(|m| m.device == device && is_listed(m.right))
    }

    /// Whether a computer the log let go holds its current key: a relay can keep a removal and
    /// lose the `NewEpoch` sent with it.
    pub fn left_in_epoch(&self) -> bool {
        match &self.roster {
            None => false,
            Some(Roster::Team(team)) => team.left_in_epoch(),
            Some(Roster::Folder(folder)) => folder.left_in_epoch(),
        }
    }

    /// Whether a computer removed from the folder, or let go by `team`, may hold its current key.
    pub fn key_is_out(&self, team: Option<&Team>) -> bool {
        self.left_in_epoch()
            || self
                .all_listed()
                .iter()
                .any(|l| self.lists_let_go(team, l.device))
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
        if entry.epoch != folder.epoch() {
            return Step::Skip(SkipReason::AuthorRefused);
        }
        if signed.verify(&signer.identity, &position, clear).is_err() {
            return Step::Skip(SkipReason::BadSignature);
        }
        if folder
            .verify_changes(&signed, &position, clear, entry.author)
            .is_err()
        {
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
                        .filter(|m| is_listed(m.right))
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

    /// Whether this computer is a confirmed one of an owner's, which alone reads the access list and catches the
    /// log's epoch up to it.
    pub fn is_admin(&self, keys: &Keys) -> bool {
        match &self.roster {
            None => false,
            Some(Roster::Team(team)) => keys.device_in_team(team).is_some_and(|mine| {
                let person = team.computers().into_iter().find(|c| c.device.id == mine);
                person.is_some_and(|c| {
                    let owner = |p: &Person| p.id == c.person && p.role == Role::Owner;
                    c.confirmed && team.people().iter().any(owner)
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

    /// Keeps the key of an epoch this computer just began.
    pub fn began(&mut self, epoch: u32, key: EpochKey) {
        self.keys.push((epoch, key));
    }
}
