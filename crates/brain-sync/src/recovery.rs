//! A team recovered with the kit alone, after the relay's delay: the kit starts it, every computer
//! is told while it waits, and then the kit lets one new computer in, which takes the lost ones out
//! and puts a new kit in place of the old.

use brain_seal::{Folder, FolderOp, Held, Op, Proposable, Role, Team, TeamOp};
use brain_wire::{Id, Owners, Prove, RecoveryAct, RecoveryState, ServerMsg};

use crate::adds::{Read, of_kit};
use crate::keys::{Access, Keys};
use crate::kit::{Change, Kit, change, relay, role, store, with_kit};
use crate::log::{self, Relay, Roster, SyncError, now_ms};
use crate::remove::{Removal, commit};
use crate::team::{Party, device, folder_of, member, owner_computer, read_team};
use crate::transport::{Pushes, Transport};

const NOT_ALLOWED: SyncError = SyncError::Refused(403);
const NO_SUCH: SyncError = SyncError::Refused(404);

/// Starts a recovery with the kit. Every member is told while it waits. One that waits already goes
/// on from when it was first started.
pub fn start(transport: &dyn Transport, kit: &Kit) -> Result<RecoveryState, SyncError> {
    of_team(transport, &kit.access, kit.org()).post("recovery", &RecoveryAct::Started)
}

/// Whether a recovery waits and when its release is first taken, asked by a computer of the team or
/// by its kit.
pub fn status(
    transport: &dyn Transport,
    access: &Access,
    org: Id,
) -> Result<RecoveryState, SyncError> {
    of_team(transport, access, org).get("recovery")
}

/// Notes for `status`, which sends nothing, whether a recovery waits and how many owners the team
/// has.
pub fn note(p: &Party<'_>) -> Result<(), SyncError> {
    let waits = status(p.transport, p.access, p.keys.org)?;
    p.state.set_release_ms(waits.release_ms).map_err(store)?;
    let team = log::team(p.state, p.keys)?.ok_or(SyncError::Conflict)?;
    let people = team.people();
    let owners = people.iter().filter(|p| p.role == Role::Owner);
    p.state.set_owners(owners.count()).map_err(store)
}

/// `status` asked with the kit's own key.
pub fn status_of_kit(transport: &dyn Transport, kit: &Kit) -> Result<RecoveryState, SyncError> {
    status(transport, &kit.access, kit.org())
}

fn of_team<'a>(transport: &'a dyn Transport, access: &'a Access, org: Id) -> Relay<'a> {
    Relay {
        transport,
        access,
        org,
        log: org,
    }
}

/// Every log of the team, as the relay's socket names them to the kit, which each of them lists.
/// The team log says nothing of its folders.
pub fn logs(socket: &dyn Pushes, kit: &Kit) -> Result<Vec<Id>, SyncError> {
    loop {
        match socket.next().map_err(|_| SyncError::Offline)? {
            ServerMsg::Challenge(challenge) => {
                let proof = Prove::sign(&kit.access.key, challenge);
                socket.prove(proof).map_err(|_| SyncError::Offline)?;
            }
            ServerMsg::Heads(heads) => {
                socket.close();
                return Ok(heads.into_iter().map(|(log, _)| log).collect());
            }
            ServerMsg::Head(..) | ServerMsg::Recovery(_) => {}
        }
    }
}

/// A computer that is or was an owner's, as a person who lost one picks from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnerComputer {
    pub id: Id,
    pub name: String,
    pub person: Id,
    pub person_name: String,
    /// The key it signs its requests with.
    pub access: [u8; 32],
    /// Whether its person is an owner now.
    pub owner: bool,
    /// Whether it was taken out of the team already.
    pub gone: bool,
}

/// The confirmed computers of the team's owners, as the kit reads them, and then any other that
/// added one that is still there, gone itself or a member's now.
pub fn owner_computers(
    transport: &dyn Transport,
    state: &crate::State,
    kit: &Kit,
) -> Result<Vec<OwnerComputer>, SyncError> {
    owners_computers(&of_kit(transport, state, kit))
}

/// The same, as an owner's computer reads them, which reads the folders too.
pub fn owners_computers(p: &Party<'_>) -> Result<Vec<OwnerComputer>, SyncError> {
    let read = Read::of(p)?;
    let team = &read.team;
    let people = team.people();
    let computers = team.computers();
    let owners = computers.iter().filter(|c| c.confirmed).filter_map(|c| {
        let person = people.iter().find(|p| p.id == c.person)?;
        (person.role == Role::Owner).then(|| OwnerComputer {
            id: Id(c.device.id),
            access: c.device.access,
            name: c.device.computer.clone(),
            person: Id(person.id),
            person_name: person.name.clone(),
            owner: true,
            gone: false,
        })
    });
    let removed = team.removed();
    let others = read.others_who_added().into_iter().filter_map(|added| {
        let held = computers.iter().find(|c| c.device.id == added.device.0);
        let held = held.map(|c| (c.person, c.device.access));
        let gone = removed.iter().find(|r| r.device == added.device.0);
        let (person, access) = held.or(gone.map(|r| (r.person, r.access)))?;
        Some(OwnerComputer {
            id: added.device,
            access,
            name: added.name.clone(),
            person: Id(person),
            person_name: added.person.clone(),
            owner: added.owner,
            gone: added.gone,
        })
    });
    Ok(owners.chain(others).collect())
}

fn team_of_kit(
    transport: &dyn Transport,
    state: &crate::State,
    kit: &Kit,
) -> Result<Team, SyncError> {
    let (org, keys) = (kit.org(), &kit.keys);
    log::pull_control(state, transport, &kit.access, org, keys)?;
    log::team(state, keys)?.ok_or(SyncError::Conflict)
}

/// What a recovery makes of the team.
pub struct Release<'a> {
    /// The kit the team has, and the one that takes over, kept and proved before this is called.
    pub kit: &'a Kit,
    pub next: &'a Kit,
    /// The owner whose new computer this is.
    pub person: Id,
    /// This computer's name, as the team will show it.
    pub computer: &'a str,
    /// The owner computers that are gone. Any other stays an owner's.
    pub lost: &'a [Id],
    /// Every log of the team, as `logs` names them.
    pub logs: &'a [Id],
}

/// Takes a recovery whose delay has passed, on a new computer whose keys the caller has saved.
///
/// (1) The kit alone tells the relay that this computer is an owner's. (2) On the team log the kit
/// voids what it cannot follow, if anything, and adds this computer. (3) On each folder it does the
/// same and grants this computer. (4) This computer takes the lost ones out and puts the new kit in
/// place, as any change with the kit does. Each step already made is passed over, so a release cut
/// short is finished by calling this again with the same two kits.
pub fn release(p: &Party<'_>, r: &Release<'_>) -> Result<Removal, SyncError> {
    let mine = p.keys.access_key();
    let org = p.keys.org;
    if !is_owner(p)? {
        let state = match status(p.transport, p.access, org) {
            // The relay does not list this computer yet.
            Err(SyncError::Refused(403)) => None,
            state => Some(state?),
        };
        if state.is_none() {
            post_owners(p, r, mine)?;
        }
        if log::lost(p.state, &relay(p, org), &r.kit.keys)?.is_some() {
            with_kit(p, r.kit, org)?;
        }
        let kit_side = by_kit(p, r.kit);
        log::pull_control(p.state, p.transport, p.access, org, &r.kit.keys)?;
        let team = log::team(p.state, &r.kit.keys)?.ok_or(SyncError::Conflict)?;
        let people = team.people();
        let person = people.iter().find(|person| person.id == r.person.0);
        let person = person.ok_or(NO_SUCH)?;
        let add = Proposable::AddDevice {
            person: person.id,
            name: person.name.clone(),
            device: device(&p.keys.seed, org, r.computer.into()),
        };
        let added = commit(&kit_side, org, &[], &|roster| match roster {
            Roster::Team(team) if team.computers().iter().any(|c| c.device.access == mine) => {
                Vec::new()
            }
            _ => vec![Op::Team(TeamOp::Change(add.clone()))],
        });
        if !added || !is_owner(p)? {
            return Err(SyncError::Conflict);
        }
    }
    let team = log::team(p.state, p.keys)?.ok_or(SyncError::Conflict)?;
    let mut unread = Vec::new();
    for log in r.logs.iter().filter(|log| **log != org) {
        if let Err(error) = join_folder(p, r.kit, &team, *log) {
            // A ticket that ran out or a relay that is gone fails every folder alike.
            if matches!(error, SyncError::Offline | SyncError::TicketExpired) {
                return Err(error);
            }
            unread.push(*log);
        }
    }
    let wanted = Change {
        remove: r.lost,
        revoke: &[],
        demote: &[],
        kit: Some(r.next),
    };
    let mut done = change(p, &[r.kit, r.next], &wanted)?;
    done.done.retain(|log| !unread.contains(log));
    done.waiting.retain(|log| !unread.contains(log));
    done.waiting.extend(unread);
    Ok(done)
}

/// Whether the team log lists this computer as an owner's.
fn is_owner(p: &Party<'_>) -> Result<bool, SyncError> {
    match read_team(p) {
        Ok(team) => Ok(owner_computer(&team, p.keys).is_some()),
        // Not listed at the relay, or listed and with nothing in the log it can open.
        Err(SyncError::Refused(403) | SyncError::Removed) => {
            // Asked before it is listed, which is no reason to stop the log.
            p.state.restart(p.keys.org).map_err(store)?;
            Ok(false)
        }
        Err(error) => Err(error),
    }
}

/// The one `/owners` the kit may post alone: this computer and every owner's that is not lost.
fn post_owners(p: &Party<'_>, r: &Release<'_>, mine: [u8; 32]) -> Result<(), SyncError> {
    let team = team_of_kit(p.transport, p.state, r.kit)?;
    let kept = team.computers().into_iter().filter(|c| {
        c.confirmed
            && role(&team, c.person) == Some(Role::Owner)
            && !r.lost.contains(&Id(c.device.id))
    });
    let waits = status_of_kit(p.transport, r.kit)?;
    let owners = Owners {
        number: waits.number + 1,
        admins: [mine]
            .into_iter()
            .chain(kept.map(|c| c.device.access))
            .collect(),
        recovery: r.kit.key(),
        at_ms: now_ms(),
        kit_signature: [0; 64],
    };
    let relay = of_team(p.transport, &r.kit.access, r.kit.org());
    relay.tell("owners", &owners.sign(&r.kit.access.key, r.kit.org()))
}

/// The kit writing what this computer commits.
fn by_kit<'a>(p: &Party<'a>, kit: &'a Kit) -> Party<'a> {
    Party {
        transport: p.transport,
        state: p.state,
        access: p.access,
        keys: &kit.keys,
    }
}

/// Grants this computer `log`, by the kit.
fn join_folder(p: &Party<'_>, kit: &Kit, team: &Team, log: Id) -> Result<(), SyncError> {
    let mine = p.keys.access_key();
    let is_admin = |folder: &Folder| {
        let members = folder.members();
        let me = members.iter().find(|m| m.access == mine);
        me.is_some_and(|m| m.right == Held::Admin)
    };
    let own = |p: &Party<'_>| -> Result<bool, SyncError> {
        match log::pull_control(p.state, p.transport, p.access, log, p.keys) {
            Ok(_) => {}
            Err(SyncError::Removed) => return Ok(false),
            Err(error) => return Err(error),
        }
        Ok(folder_of(p.state, p.keys, Some(team), log).is_some_and(|f| is_admin(&f)))
    };
    if own(p)? {
        return Ok(());
    }
    if log::lost(p.state, &relay(p, log), &kit.keys)?.is_some() {
        with_kit(p, kit, log)?;
    }
    let computers = team.computers();
    let me = computers.iter().find(|c| c.device.access == mine);
    let me = member(&me.ok_or(SyncError::Conflict)?.device, Held::Admin);
    let granted = commit(&by_kit(p, kit), log, &[], &|roster| match roster {
        Roster::Folder(folder) if is_admin(folder) => Vec::new(),
        _ => vec![Op::Folder(FolderOp::Grant { member: me.clone() })],
    });
    match granted && own(p)? {
        true => Ok(()),
        false => Err(NOT_ALLOWED),
    }
}

/// This computer's keys of the team `kit` is of. The caller saves them before `release`, with the
/// machine's own hash set.
pub fn new_keys(kit: &Kit) -> Keys {
    let seed = brain_seal::DeviceSeed::random();
    Keys {
        inviter: seed.identity(kit.org().0).public().hash(),
        seed,
        org: kit.org(),
        genesis: kit.keys.genesis,
        machine: [0; 32],
        relay: kit.keys.relay.clone(),
    }
}
