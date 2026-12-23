//! Making a team, sharing a folder with it, taking a folder a teammate shared, and the owner pass
//! that keeps every folder's members in step with the team log. Nothing here asks the person: the
//! caller has had its yes before it calls, and checks a folder's name and path itself.
//!
//! An input that names nothing usable (a ticket that does not read, an empty relay, a person not
//! in the team) is `SyncError::Refused(400)` or `Refused(404)` before any request is sent, and a
//! computer that may not do what it asks is `Refused(403)`.

use std::path::Path;

use brain_seal::codes::{RecoveryCode, check_name, computer_name};
use brain_seal::{
    Anchor, Canonical, Clear, Device, DeviceSeed, EpochKey, Folder, FolderOp, Held, Listing,
    Logged, Member, Op, Payload, Position, Proposable, Role, Sealed, SignedOp, Team, TeamOp,
    log_keys, open_payload, seal_payload,
};
use brain_wire::{AccessWrite, Commit, Entry, Head, Id, Listed, Page, Right, SUITE, Ticket};
use ed25519_dalek::SigningKey;
use zeroize::Zeroizing;

use crate::keys::{Access, Keys};
use crate::kit::role;
use crate::log::{self, Relay, Roster, SyncError, now_ms};
use crate::remove::commit;
use crate::state::State;
use crate::transport::Transport;

mod pass;

pub use pass::owner_pass;
pub(crate) use pass::{folder_pass, note_kept, note_waiting};

/// The most members a `Create` lists, as `brain_seal` holds it: the rest are granted by the
/// owner pass, one an entry.
const MOST_CREATED: usize = 100;

/// The name the recovery kit's computer has in the team log.
pub(crate) const KIT_NAME: &str = "recovery-kit";

const BAD_INPUT: SyncError = SyncError::Refused(400);
const NOT_ALLOWED: SyncError = SyncError::Refused(403);
const NO_SUCH: SyncError = SyncError::Refused(404);
/// A name two people have, or a folder already mapped elsewhere.
const TAKEN: SyncError = SyncError::Refused(409);
/// A person with no confirmed computer, whom a share would not reach.
const NOT_YET: SyncError = SyncError::Refused(412);

/// What a team call works on: the transport, `sync.db`, the access this computer presents and its
/// keys.
pub struct Party<'a> {
    pub transport: &'a dyn Transport,
    pub state: &'a State,
    pub access: &'a Access,
    pub keys: &'a Keys,
}

/// A team made on this computer and not yet sent: its seed, its recovery kit and its first entry.
/// Nothing leaves the computer until `commit`. No `Debug`: it holds the seed and the kit.
pub struct Founding {
    seed: DeviceSeed,
    org: Id,
    relay: String,
    ticket: Zeroizing<String>,
    genesis: Entry,
    listed: Vec<Listed>,
    kit: Zeroizing<String>,
}

/// A new random id.
fn random_id() -> [u8; 16] {
    let mut id = [0; 16];
    getrandom::fill(&mut id).expect("the system has randomness");
    id
}

pub(crate) fn device(seed: &DeviceSeed, org: Id, computer: String) -> Device {
    Device {
        id: random_id(),
        computer,
        identity: seed.identity(org.0).public(),
        wrap: seed.wrap_key(org.0).1,
        access: seed.access(org.0).verifying_key().to_bytes(),
    }
}

pub(crate) fn member(device: &Device, right: Held) -> Member {
    Member {
        device: device.id,
        computer: device.computer.clone(),
        identity: device.identity.clone(),
        wrap: device.wrap.clone(),
        access: device.access,
        right,
        not_after: None,
    }
}

fn position(entry: &Entry) -> Position {
    Position {
        org: entry.org.0,
        log: entry.log.0,
        seq: entry.seq,
        prev: entry.prev,
        epoch: entry.epoch,
    }
}

/// The first entry of a log: `op`, signed by `by`, sealed under `key` and framed by `access`.
fn first_entry(
    org: Id,
    log: Id,
    access: &SigningKey,
    key: &EpochKey,
    clear: Clear,
    sign: impl FnOnce(&Position, &Clear) -> SignedOp,
) -> Entry {
    let mut entry = Entry {
        suite: SUITE,
        org,
        log,
        seq: 1,
        prev: [0; 32],
        epoch: 1,
        author: access.verifying_key().to_bytes(),
        blobs: Vec::new(),
        payload: Vec::new(),
        signature: [0; 64],
    };
    let signed = sign(&position(&entry), &clear);
    let plain = Sealed::Op(signed).to_bytes();
    entry.payload = Payload {
        sealed: seal_payload(key, &entry.header_bytes(), &plain),
        clear,
    }
    .to_bytes();
    entry.sign(access);
    entry
}

/// The relay's list for a log's first commit, which removes no one yet.
fn first_list(list: Vec<Listing>) -> Result<Vec<Listed>, SyncError> {
    list.into_iter()
        .map(|listing| {
            let right = match listing.right {
                Held::Read => Right::Read,
                Held::Write => Right::Write,
                Held::Admin => Right::Admin,
                Held::Recover => Right::Recover,
                Held::Removed { .. } => return Err(BAD_INPUT),
            };
            Ok(Listed {
                key: listing.key,
                right,
                not_after: listing.not_after,
            })
        })
        .collect()
}

/// Sends a log's first commit and keeps it as read: the entry, the head and the cursor past it.
fn send_first(
    state: &State,
    relay: &Relay<'_>,
    entry: Entry,
    keys: Vec<Listed>,
) -> Result<(), SyncError> {
    let head = Head {
        seq: entry.seq,
        hash: entry.hash(),
    };
    let commit = Commit {
        entries: vec![entry.clone()],
        access: Some(AccessWrite {
            replaces: 0,
            epoch: 1,
            keys,
        }),
    };
    if let Err(error) = relay.tell("entries", &commit) {
        // Only the reply may be lost: the entry is read back before this is called a failure.
        match landed(relay, &entry) {
            Some(true) => {}
            Some(false) => return Err(error),
            // Nothing says whether the team is there.
            None => return Err(SyncError::Offline),
        }
    }
    if !state.put_control(&entry).map_err(store)? {
        return Err(SyncError::Forked);
    }
    state.raise_high_water(relay.log, head).map_err(store)?;
    state.set_cursor(relay.log, head.seq).map_err(store)
}

/// Whether the relay serves `entry` as the first of its log. None where it could not say.
fn landed(relay: &Relay<'_>, entry: &Entry) -> Option<bool> {
    let page: Result<Page, _> = relay.get("entries?after=0");
    match page {
        Ok(page) => Some(
            page.entries
                .first()
                .is_some_and(|e| e.hash() == entry.hash()),
        ),
        Err(SyncError::Offline | SyncError::Refused(429 | 500..)) => None,
        Err(_) => Some(false),
    }
}

fn store(error: anyhow::Error) -> SyncError {
    SyncError::Store(format!("{error:#}"))
}

/// Makes a team: a new seed, a recovery kit and the team log's first entry, all on this computer.
/// `computer` is this computer's name and `person` the creator's, both as the team will show them.
/// The organisation comes from the ticket, read but not verified, as only the relay can verify it.
pub fn found(
    relay: &str,
    ticket: &str,
    computer: &str,
    person: &str,
) -> Result<Founding, SyncError> {
    let org = Ticket::org_unverified(ticket).map_err(|_| BAD_INPUT)?;
    check_name(person).map_err(|_| BAD_INPUT)?;
    if relay.is_empty() {
        return Err(BAD_INPUT);
    }
    let seed = DeviceSeed::random();
    let kit_seed = DeviceSeed::random();
    let first = device(&seed, org, computer_name(computer, &[]));
    let recovery = device(&kit_seed, org, KIT_NAME.into());
    let key = EpochKey::random();
    let by = first.id;
    let op = Op::Team(TeamOp::Genesis {
        person: random_id(),
        name: person.into(),
        recovery,
        first,
    });
    let to = log::recipients(&op, None, None)?;
    let clear = Clear::new(org.0, org.0, 1, &key, None, &to).map_err(|_| BAD_INPUT)?;
    let identity = seed.identity(org.0);
    let access = seed.access(org.0);
    let mut signed = None;
    let genesis = first_entry(org, org, &access, &key, clear, |at, clear| {
        let op = SignedOp::new(op, by, &identity, at, clear);
        signed = Some((op.clone(), clear.clone()));
        op
    });
    let (op, clear) = signed.expect("the entry was signed");
    // Judged as every reader will judge it, before anything is shown.
    let team = Team::from_genesis(&op, &position(&genesis), &clear, genesis.hash())
        .map_err(|_| BAD_INPUT)?;
    let kit = RecoveryCode {
        seed: kit_seed,
        org: org.0,
        genesis: genesis.hash(),
        relay: relay.into(),
        ticket: ticket.into(),
    };
    Ok(Founding {
        seed,
        org,
        relay: relay.into(),
        ticket: Zeroizing::new(ticket.into()),
        listed: first_list(team.access_list())?,
        genesis,
        kit: kit.to_text(),
    })
}

impl Founding {
    /// The recovery kit as the person copies it down. It is written nowhere.
    pub fn kit(&self) -> &str {
        &self.kit
    }

    /// This computer's keys of the team. The caller sets `Keys::machine` from the system,
    /// which this crate does not read.
    pub fn keys(&self) -> Keys {
        Keys {
            inviter: self.seed.identity(self.org.0).public().hash(),
            seed: DeviceSeed::from_bytes(&self.seed.to_bytes()),
            org: self.org,
            genesis: self.genesis.hash(),
            machine: [0; 32],
            relay: self.relay.clone(),
        }
    }

    /// Sends the team log's first commit, and may be called again after a failure. The caller
    /// saves `keys` and the ticket before this, so that no team is left whose seed was lost.
    pub fn commit(&self, transport: &dyn Transport, state: &State) -> Result<(), SyncError> {
        let access = Access {
            key: self.seed.access(self.org.0),
            ticket: self.ticket.to_string(),
        };
        let relay = Relay {
            transport,
            access: &access,
            org: self.org,
            log: self.org,
        };
        send_first(state, &relay, self.genesis.clone(), self.listed.clone())
    }
}

/// The one person of the team named `name`; none where nobody or more than one is.
pub fn person_named(p: &Party<'_>, name: &str) -> Result<Option<Id>, SyncError> {
    let people = read_team(p)?.people().to_vec();
    let mut named = people.iter().filter(|person| person.name == name);
    let first = named.next().map(|person| Id(person.id));
    Ok(first.filter(|_| named.next().is_none()))
}

/// Makes `person`, a member, an owner, and grants each of their computers every folder held here.
/// False where the relay kept the right of a computer it once lowered: only `kit::change`, with
/// the recovery kit, makes that one an owner's again.
pub fn set_owner(p: &Party<'_>, person: Id) -> Result<bool, SyncError> {
    let team = read_team(p)?;
    owner_computer(&team, p.keys).ok_or(NOT_ALLOWED)?;
    let role = role(&team, person.0).ok_or(NO_SUCH)?;
    if role != Role::Owner {
        let op = Op::Team(TeamOp::Change(Proposable::SetRole {
            person: person.0,
            role: Role::Owner,
        }));
        let made = commit(p, p.keys.org, &[], &|roster| match roster {
            Roster::Team(team) if crate::kit::role(team, person.0) == Some(Role::Owner) => {
                Vec::new()
            }
            _ => vec![op.clone()],
        });
        if !made {
            return Err(SyncError::Offline);
        }
    }
    owner_pass(p)?;
    Ok(p.state.kept_owners().map_err(store)? == 0)
}

/// Reads the team log to its head and takes it as applied: it has no files.
pub(crate) fn read_team(p: &Party<'_>) -> Result<Team, SyncError> {
    let org = p.keys.org;
    let pulled = log::pull(p.state, p.transport, p.access, org, p.keys)?;
    p.state
        .written(org, &[], Some(pulled.cursor))
        .map_err(store)?;
    log::team(p.state, p.keys)?.ok_or(SyncError::Conflict)
}

/// This computer's id, where it is a confirmed computer of an owner.
pub(crate) fn owner_computer(team: &Team, keys: &Keys) -> Option<brain_seal::Id> {
    let mine = keys.device_in_team(team)?;
    let computer = team
        .computers()
        .into_iter()
        .find(|c| c.device.id == mine && c.confirmed)?;
    let owner = team
        .people()
        .iter()
        .any(|p| p.id == computer.person && p.role == Role::Owner);
    owner.then_some(mine)
}

/// The owner named `name` who is not this computer's person, where one and no other is.
pub fn other_owner_named(p: &Party<'_>, name: &str) -> Result<Option<Id>, SyncError> {
    let team = read_team(p)?;
    let me = owner_computer(&team, p.keys).ok_or(NOT_ALLOWED)?;
    let computers = team.computers();
    let mine = computers.iter().find(|c| c.device.id == me);
    let people = team.people();
    let mut named = people.iter().filter(|person| {
        person.name == name
            && person.role == Role::Owner
            && mine.is_some_and(|c| c.person != person.id)
    });
    let first = named.next().map(|person| Id(person.id));
    Ok(first.filter(|_| named.next().is_none()))
}

/// Makes a folder log for the folder at `path`, named `name`, granting every computer of each of
/// `people` (person names as the team log holds them) besides the owners, in one commit, and maps
/// it to `path` here. Returns the new log. A `Create` holds at most 100 computers: past that this
/// call grants the rest after it, and what it cannot is left to the next owner pass.
pub fn share(p: &Party<'_>, path: &Path, name: &str, people: &[String]) -> Result<Id, SyncError> {
    let team = read_team(p)?;
    let me = owner_computer(&team, p.keys).ok_or(NOT_ALLOWED)?;
    let everyone = team.people();
    let mut named = Vec::new();
    for wanted in people {
        let mut of_name = everyone.iter().filter(|p| p.name == *wanted);
        let person = of_name.next().ok_or(NO_SUCH)?;
        // Two people of one name: which was meant is not for this to guess.
        if of_name.next().is_some() {
            return Err(TAKEN);
        }
        let reached = team
            .computers()
            .iter()
            .any(|c| c.confirmed && c.person == person.id);
        if !reached {
            return Err(NOT_YET);
        }
        if !named.contains(&person.id) {
            named.push(person.id);
        }
    }
    let computers: Vec<_> = team
        .computers()
        .into_iter()
        .filter(|c| c.confirmed && c.device.id != me)
        .collect();
    let role = |person| everyone.iter().find(|p| p.id == person).map(|p| p.role);
    let mine = team.computers().into_iter().find(|c| c.device.id == me);
    let mine = mine.ok_or(SyncError::Removed)?;
    // This computer, the kit, one computer of each person named, then the rest, so that past the
    // cap each person named still has a computer listed for the owner pass to follow.
    let mut members = vec![
        member(&mine.device, Held::Admin),
        member(team.kit(), Held::Recover),
    ];
    let mut rest = Vec::new();
    for c in &computers {
        let owner = role(c.person) == Some(Role::Owner);
        if !owner && !named.contains(&c.person) {
            continue;
        }
        let right = if owner { Held::Admin } else { Held::Write };
        let first_of_theirs = !owner
            && !members.iter().any(|m| {
                computers
                    .iter()
                    .any(|o| o.device.id == m.device && o.person == c.person)
            });
        if first_of_theirs {
            members.push(member(&c.device, right));
        } else {
            rest.push(member(&c.device, right));
        }
    }
    members.extend(rest);
    let past_the_cap = members.len() > MOST_CREATED;
    members.truncate(MOST_CREATED);

    let org = p.keys.org;
    let log = Id(random_id());
    let key = EpochKey::random();
    let identity = p.keys.seed.identity(org.0);
    let op = Op::Folder(FolderOp::Create {
        name: name.into(),
        members,
    });
    let to = log::recipients(&op, None, Some(&team))?;
    let clear = Clear::new(org.0, log.0, 1, &key, None, &to).map_err(|_| BAD_INPUT)?;
    let mut signed = None;
    let entry = first_entry(org, log, &p.access.key, &key, clear, |at, clear| {
        let op = SignedOp::new(op, me, &identity, at, clear);
        signed = Some((op.clone(), clear.clone()));
        op
    });
    let (op, clear) = signed.expect("the entry was signed");
    let folder = Folder::create(
        &op,
        &position(&entry),
        &clear,
        entry.hash(),
        &Anchor::Team(&team),
    )
    .map_err(|_| BAD_INPUT)?;
    let relay = Relay {
        transport: p.transport,
        access: p.access,
        org,
        log,
    };
    send_first(p.state, &relay, entry, first_list(folder.access_list())?)?;
    p.state.set_folder(log, path).map_err(store)?;
    // The folder stands and is mapped: a grant that fails here is made by the next owner pass.
    if past_the_cap {
        let _ = folder_pass(p, log, &[], &[]);
    }
    // The folder is shared either way, and the next owner pass reads them back too.
    let _ = note_kept(p);
    Ok(log)
}

/// The folder `log` as the control entries held here say it is, judged against the team log, or
/// behind a pin for a partner. None where it does not open to this computer.
pub(crate) fn folder_of(
    state: &State,
    keys: &Keys,
    team: Option<&Team>,
    log: Id,
) -> Option<Folder> {
    let held = state.control(log).ok()?;
    let read: Vec<(&Entry, Vec<u8>, Payload)> = held
        .iter()
        .filter(|entry| entry.verify().is_ok())
        .filter_map(|entry| {
            let payload = Payload::from_bytes(&entry.payload).ok()?;
            Some((entry, entry.header_bytes(), payload))
        })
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
    let anchor = match team {
        Some(team) => Anchor::Team(team),
        None => Anchor::Pinned(keys.genesis),
    };
    let epochs = log_keys(&logged, &keys.seed, keys.org.0, &anchor).ok()?;
    let mut folder: Option<Folder> = None;
    for at in &logged {
        let Some((_, key)) = epochs.iter().find(|(e, _)| *e == at.position.epoch) else {
            continue;
        };
        let Ok(plain) = open_payload(key, at.header, &at.payload.sealed) else {
            continue;
        };
        let Ok(Sealed::Op(op)) = Sealed::from_bytes(&plain) else {
            continue;
        };
        let clear = &at.payload.clear;
        match &mut folder {
            None => folder = Folder::create(&op, &at.position, clear, at.hash, &anchor).ok(),
            Some(folder) => {
                // A refused entry changes nothing, as it does for every reader.
                let _ = folder.apply(&op, &at.position, clear, at.hash);
            }
        }
    }
    folder.filter(|f| keys.device_in_folder(f).is_some())
}

/// Whether `folder` lists this computer and has not removed it.
fn lists_still(folder: &Folder, keys: &Keys) -> bool {
    let mine = keys.device_in_folder(folder);
    folder
        .members()
        .iter()
        .any(|m| Some(m.device) == mine && !matches!(m.right, Held::Removed { .. }))
}

/// The folder logs this computer is granted and has no folder for yet, each with its name. A log
/// is known here once the daemon has pulled it, which it does for every log the socket names.
pub fn offered(p: &Party<'_>) -> Result<Vec<(Id, String)>, SyncError> {
    let org = p.keys.org;
    let team = log::team(p.state, p.keys)?;
    let mut offered = Vec::new();
    for log in p.state.logs().map_err(store)? {
        if log == org || p.state.folder(log).map_err(store)?.is_some() {
            continue;
        }
        // A grant after a removal waits until that removal's wipe is over.
        if p.state.wipe(log).map_err(store)?.is_some() {
            continue;
        }
        if let Some(folder) = folder_of(p.state, p.keys, team.as_ref(), log)
            && lists_still(&folder, p.keys)
        {
            offered.push((log, folder.name().to_string()));
        }
    }
    Ok(offered)
}

/// Takes a folder a teammate shared into `path` here, and records the person's yes, which is also
/// their consent to the wipe of what it received should this computer be removed. A log not read
/// here is `Refused(404)`, and one already in another folder, or whose wipe still runs and would
/// delete what the folder receives, `Refused(409)`.
pub fn accept(state: &State, log: Id, path: &Path) -> Result<(), SyncError> {
    let held = state.control(log).map_err(store)?;
    // The team log is read here too, and is no folder.
    if held.first().is_none_or(|e| e.log == e.org) {
        return Err(NO_SUCH);
    }
    if state.wipe(log).map_err(store)?.is_some() {
        return Err(TAKEN);
    }
    match state.folder(log).map_err(store)? {
        Some(held) if held == path => return Ok(()),
        Some(_) => return Err(TAKEN),
        None => {}
    }
    state.set_folder(log, path).map_err(store)?;
    state.record_consent(log, now_ms()).map_err(store)
}
