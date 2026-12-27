//! Making a team, sharing a folder with it, taking a folder a teammate shared, and the owner pass
//! that keeps every folder's members in step with the team log. Nothing here asks the person: the
//! caller has had its yes before it calls, and checks a folder's name and path itself.
//!
//! An input that names nothing usable (a ticket that does not read, an empty relay, a person not
//! in the team) is `SyncError::Refused(400)` or `Refused(404)` before any request is sent, and a
//! computer that may not do what it asks is `Refused(403)`.

use brain_seal::codes::{RecoveryCode, check_name, computer_name};
use brain_seal::{
    Anchor, Canonical, Clear, Device, DeviceSeed, EpochKey, Folder, FolderOp, Held, Listing,
    MOST_CREATED, Member, Op, Payload, Person, Position, Role, Sealed, SignedOp, Team, TeamOp,
    seal_payload,
};
use brain_wire::{AccessWrite, Commit, Entry, Head, Id, Listed, Page, SUITE, Ticket};
use ed25519_dalek::SigningKey;
use zeroize::Zeroizing;

use crate::keys::{Access, Keys};
use crate::log::{
    self, ListedBy, MOST, Relay, Replay, Roster, SyncError, is_known, is_listed, now_ms, position,
};
use crate::state::{State, VaultFolder};
use crate::transport::Transport;

mod pass;

pub use pass::owner_pass;
pub(crate) use pass::{folder_pass, grant_joined};

/// The name the recovery kit's computer has in the team log.
const KIT_NAME: &str = "recovery-kit";

const BAD_INPUT: SyncError = SyncError::Refused(400);
const NOT_ALLOWED: SyncError = SyncError::Refused(403);
const NO_SUCH: SyncError = SyncError::Refused(404);
/// A folder already mapped elsewhere, or that holds or is inside another one, or whose wipe still runs.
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
pub(crate) fn random_id() -> [u8; 16] {
    let mut id = [0; 16];
    getrandom::fill(&mut id).expect("the system has randomness");
    id
}

fn device(seed: &DeviceSeed, org: Id, computer: String) -> Device {
    Device {
        id: random_id(),
        computer,
        identity: seed.identity(org.0).public(),
        wrap: seed.wrap_key(org.0).1,
        access: seed.access(org.0).verifying_key().to_bytes(),
    }
}

fn member(device: &Device, right: Held) -> Member {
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
    log::listed(list, |_| None)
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
    let team = Team::from_genesis(
        &op,
        &position(&genesis),
        &clear,
        genesis.hash(),
        genesis.author,
    )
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
            most: MOST,
        };
        send_first(state, &relay, self.genesis.clone(), self.listed.clone())
    }
}

/// Reads the team log to its head and takes it as applied: it has no files.
pub(crate) fn read_team(p: &Party<'_>) -> Result<Team, SyncError> {
    let org = p.keys.org;
    loop {
        let pulled = log::pull(p.state, p.transport, p.access, org, p.keys)?;
        p.state
            .written(org, &[], Some(pulled.cursor))
            .map_err(store)?;
        if !pulled.more {
            break;
        }
    }
    log::team(p.state, p.keys)?.ok_or(SyncError::Conflict)
}

/// This computer's id, where it is a confirmed computer of an owner.
pub(crate) fn owner_computer(team: &Team, keys: &Keys) -> Option<brain_seal::Id> {
    let mine = keys.device_in_team(team)?;
    is_owners(team, mine).then_some(mine)
}

/// Whether `device` is a confirmed computer of someone who is an owner now.
fn is_owners(team: &Team, device: brain_seal::Id) -> bool {
    let computers = team.computers();
    let computer = computers.iter().find(|c| c.device.id == device);
    computer.is_some_and(|c| {
        let owner = |p: &Person| p.id == c.person && p.role == Role::Owner;
        c.confirmed && team.people().iter().any(owner)
    })
}

/// Makes a folder log for the folder `at`, named `name`, granting every computer of each of
/// `people` (person names as the team log holds them) besides the owners, in one commit, and maps
/// it to that folder here. Returns the new log. A `Create` holds at most 100 computers: past that this
/// call grants the rest after it, and what it cannot is left to the next owner pass. More people
/// than one `Create` holds a computer of are refused.
pub fn share(
    p: &Party<'_>,
    at: VaultFolder<'_>,
    name: &str,
    people: &[String],
) -> Result<Id, SyncError> {
    let team = read_team(p)?;
    let me = owner_computer(&team, p.keys).ok_or(NOT_ALLOWED)?;
    let log = Id(random_id());
    if p.state.is_taken(log, at).map_err(store)? {
        return Err(TAKEN);
    }
    let mut everyone = team.people();
    // Of people of one name, only one has a computer.
    everyone.retain(|p| team.computers().iter().any(|c| c.person == p.id));
    let mut named = Vec::new();
    for wanted in people {
        let person = everyone.iter().find(|p| p.name == *wanted).ok_or(NO_SUCH)?;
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
    // One person left out would never be told.
    if members.len() > MOST_CREATED {
        return Err(BAD_INPUT);
    }
    members.extend(rest);
    let past_the_cap = members.len() > MOST_CREATED;
    members.truncate(MOST_CREATED);

    let org = p.keys.org;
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
        entry.author,
        &Anchor::Team(&team),
    )
    .map_err(|_| BAD_INPUT)?;
    let relay = Relay {
        transport: p.transport,
        access: p.access,
        org,
        log,
        most: MOST,
    };
    send_first(p.state, &relay, entry, first_list(folder.access_list())?)?;
    let let_in: Vec<_> = folder.members().iter().map(|m| (m.device, 1)).collect();
    p.state.set_let_in(log, &let_in).map_err(store)?;
    p.state.set_folder(log, at).map_err(store)?;
    // The folder stands and is mapped: a grant that fails here is made by the next owner pass.
    if past_the_cap {
        let _ = folder_pass(p, log);
    }
    Ok(log)
}

/// The folder `log` as the control entries held here say it is, judged against the team log, or
/// behind a pin for a partner, with who listed each of its computers. None where it does not open
/// to this computer.
fn read_folder(
    state: &State,
    keys: &Keys,
    team: Option<&Team>,
    log: Id,
) -> Option<(Folder, Vec<ListedBy>)> {
    let held = state.control(log).ok()?;
    let held: Vec<&Entry> = held.iter().collect();
    let anchor = match team {
        Some(team) => Anchor::Team(team),
        None => Anchor::Pinned(keys.genesis),
    };
    let mut replay = Replay::new(&held, &keys.seed, keys.org, anchor).ok()??;
    for entry in held {
        replay.step(entry);
    }
    let Some(Roster::Folder(folder)) = replay.roster else {
        return None;
    };
    keys.device_in_folder(&folder)?;
    Some((*folder, replay.listed_by))
}

/// Whether an owner of now listed `device`. It goes by the access key that sent the entry, which
/// nobody else can sign with: a folder's admin can list keys of its own under any id.
fn vouched(team: &Team, listed_by: &[ListedBy], device: brain_seal::Id) -> bool {
    let listed = listed_by.iter().find(|l| l.device == device);
    listed.and_then(|l| l.by).is_some_and(|access| {
        let computers = team.computers();
        let sender = computers.iter().find(|c| c.device.access == access);
        sender.is_some_and(|c| is_owners(team, c.device.id))
    })
}

/// Each computer `folder` lists, with the entry it has been listed since.
fn listings(folder: &Folder, listed_by: &[ListedBy]) -> Vec<(brain_seal::Id, u64)> {
    let members = folder.members();
    let since = |m: &Member| listed_by.iter().find(|l| l.device == m.device);
    let listed = members.iter().filter(|m| is_listed(m.right));
    listed
        .filter_map(|m| Some((m.device, since(m)?.since)))
        .collect()
}

/// The folder `log` where this computer may take it: it is listed, by an owner of now, and so far
/// the folder lists nobody but the team's own computers and its kit. A computer the team let go can
/// still make a folder a relay will serve, and would hold its key. An owner is offered every folder
/// of the team's own: their yes is what vouches for one whose maker has gone. A partner has no team
/// log and trusts the folder's first entry by its hash.
fn offer(
    state: &State,
    keys: &Keys,
    team: Option<&Team>,
    log: Id,
) -> Option<(Folder, Vec<ListedBy>)> {
    let (folder, listed_by) = read_folder(state, keys, team, log)?;
    let ours = team.is_none_or(|team| {
        let mine = keys.device_in_folder(&folder);
        let members = folder.members();
        let mut listed = members.iter().filter(|m| is_listed(m.right));
        listed.all(|m| is_known(team, m))
            && (owner_computer(team, keys).is_some()
                || mine.is_some_and(|mine| vouched(team, &listed_by, mine)))
    });
    (ours && lists_still(&folder, keys)).then_some((folder, listed_by))
}

/// Whether `folder` lists this computer and has not removed it.
fn lists_still(folder: &Folder, keys: &Keys) -> bool {
    let mine = keys.device_in_folder(folder);
    folder
        .members()
        .iter()
        .any(|m| Some(m.device) == mine && is_listed(m.right))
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
        if let Some((folder, _)) = offer(p.state, p.keys, team.as_ref(), log) {
            offered.push((log, folder.name().to_string()));
        }
    }
    Ok(offered)
}

/// Takes a folder a teammate shared into the folder `at` here, and records the person's yes, which is also
/// their consent to the wipe of what it received should this computer be removed. A log not read
/// here, or that `offered` would not name, is `Refused(404)`. One already in another folder, or
/// whose wipe still runs and would delete what the folder receives, is `Refused(409)`.
pub fn accept(state: &State, keys: &Keys, log: Id, at: VaultFolder<'_>) -> Result<(), SyncError> {
    let held = state.control(log).map_err(store)?;
    // The team log is read here too, and is no folder.
    if held.first().is_none_or(|e| e.log == e.org) {
        return Err(NO_SUCH);
    }
    if state.wipe(log).map_err(store)?.is_some() {
        return Err(TAKEN);
    }
    match state.folder(log).map_err(store)? {
        Some(held) if held.vault == at.vault && held.path == at.path => return Ok(()),
        Some(_) => return Err(TAKEN),
        None if state.is_taken(log, at).map_err(store)? => return Err(TAKEN),
        None => {}
    }
    let team = log::team(state, keys)?;
    let (folder, listed_by) = offer(state, keys, team.as_ref(), log).ok_or(NO_SUCH)?;
    // An owner who takes a folder says yes to everyone it lists.
    if team.is_some_and(|team| owner_computer(&team, keys).is_some()) {
        let let_in = listings(&folder, &listed_by);
        state.set_let_in(log, &let_in).map_err(store)?;
    }
    // The yes first: a death between the two leaves a folder still offered, and none taken with no
    // yes kept.
    state.record_consent(log, now_ms()).map_err(store)?;
    state.set_folder(log, at).map_err(store)
}
