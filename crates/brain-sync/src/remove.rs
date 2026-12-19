//! Removing a computer from the team, or a person from one folder: each a commit that revokes,
//! rotates the key and cuts the access list, safe to repeat from where it was cut short.

use anyhow::{Result, bail};
use brain_seal::{Folder, FolderOp, Held, Op, Proposable, Role, Team, TeamOp};
use brain_wire::Id;

use crate::keys::{Access, Keys};
use crate::log::{self, SyncError};
use crate::state::State;
use crate::transport::Transport;

/// How many times a commit is tried again after the log moved on under it.
const TRIES: usize = 5;

/// What a removal has done: the logs that answered, and the logs still waiting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removal {
    pub done: Vec<Id>,
    pub waiting: Vec<Id>,
}

/// What the auditor finds wrong in the team log and the folder logs together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Finding {
    /// A folder still lists a computer the team has removed. `folder` is `Folder::log` of it.
    FolderListsRemoved { folder: Id, device: Id },
    /// A folder lacks a grant for a computer that should hold it.
    MissingGrant { folder: Id, device: Id },
    /// A `Revoke` with no `NewEpoch` after it: writes stop until the next `NewEpoch`.
    RevokeWithoutNewEpoch { folder: Id },
}

/// Removes `device` from the whole team: the team log first, then every folder it was in.
///
/// (1) One commit to the team log: `RemoveDevice`, a `NewEpoch`, and the access list with the
/// device's key `Removed`. The intent is then in the team log, and this call made again by any
/// owner finishes from it. (2) For each folder log this computer maps that still lists the device,
/// one commit: `Revoke`, a `NewEpoch`, and the list with its key `Removed`. A log that did not
/// answer is `waiting`; the removal is done only when none is.
///
/// Removing an owner's confirmed computer takes two authorities (the plan's section Two
/// authorities), which is not built: it is refused here, and nothing is sent.
pub fn remove_device(
    state: &State,
    transport: &dyn Transport,
    access: &Access,
    keys: &Keys,
    device: Id,
) -> Result<Removal> {
    let team = current_team(state, transport, access, keys)?;
    let mine = mine_as_owner(&team, keys)?;
    let removed = team.removed().iter().any(|r| r.device == device.0);
    let mut removal = Removal {
        done: Vec::new(),
        waiting: Vec::new(),
    };
    if !removed {
        let Some(target) = team
            .computers()
            .into_iter()
            .find(|c| c.device.id == device.0)
        else {
            bail!("the team lists no computer {}", device.hex());
        };
        if target.device.id == mine {
            bail!("a computer does not remove itself");
        }
        if role(&team, target.person) == Some(Role::Owner) && target.confirmed {
            bail!("removing an owner's computer takes a second owner or the recovery kit");
        }
        let op = Op::Team(TeamOp::Change(Proposable::RemoveDevice {
            device: device.0,
        }));
        if !commit(state, transport, access, keys, keys.org, || {
            Ok(vec![op.clone()])
        }) {
            removal.waiting.push(keys.org);
            return Ok(removal);
        }
    }
    removal.done.push(keys.org);
    for (folder, _) in state.folders()? {
        let ops = || revokes(state, keys, folder, &[device.0]);
        match commit(state, transport, access, keys, folder, ops) {
            true => removal.done.push(folder),
            false => removal.waiting.push(folder),
        }
    }
    Ok(removal)
}

/// Removes every computer of `person` from `folder`, in one commit. Refused for an owner, who
/// holds every folder; a demotion is a change of role first.
pub fn remove_from_folder(
    state: &State,
    transport: &dyn Transport,
    access: &Access,
    keys: &Keys,
    person: Id,
    folder: Id,
) -> Result<Removal> {
    let team = current_team(state, transport, access, keys)?;
    mine_as_owner(&team, keys)?;
    match role(&team, person.0) {
        None => bail!("the team lists no person {}", person.hex()),
        Some(Role::Owner) => bail!("an owner holds every folder"),
        Some(Role::Member) => {}
    }
    let theirs: Vec<brain_seal::Id> = team
        .computers()
        .into_iter()
        .filter(|c| c.person == person.0)
        .map(|c| c.device.id)
        .chain(
            team.removed()
                .into_iter()
                .filter(|r| r.person == person.0)
                .map(|r| r.device),
        )
        .collect();
    let ops = || revokes(state, keys, folder, &theirs);
    Ok(match commit(state, transport, access, keys, folder, ops) {
        true => Removal {
            done: vec![folder],
            waiting: Vec::new(),
        },
        false => Removal {
            done: Vec::new(),
            waiting: vec![folder],
        },
    })
}

/// What is wrong between the team log and its folder logs: a folder that still lists a computer
/// the team removed, an owner's computer a folder does not list, and a folder that revoked a
/// computer and has not begun a new epoch since, whose writes stop until it does.
pub fn audit(team: &Team, folders: &[Folder]) -> Vec<Finding> {
    let removed: Vec<brain_seal::Id> = team.removed().iter().map(|r| r.device).collect();
    let owners: Vec<brain_seal::Id> = team
        .computers()
        .into_iter()
        .filter(|c| role(team, c.person) == Some(Role::Owner))
        .map(|c| c.device.id)
        .collect();
    let mut found = Vec::new();
    for folder in folders {
        let log = Id(folder.log());
        let listed: Vec<brain_seal::Id> = folder
            .members()
            .into_iter()
            .filter(|m| !matches!(m.right, Held::Removed { .. }))
            .map(|m| m.device)
            .collect();
        for device in listed.iter().filter(|d| removed.contains(d)) {
            found.push(Finding::FolderListsRemoved {
                folder: log,
                device: Id(*device),
            });
        }
        for device in owners.iter().filter(|d| !listed.contains(d)) {
            found.push(Finding::MissingGrant {
                folder: log,
                device: Id(*device),
            });
        }
        if folder.revoked_in_epoch() {
            found.push(Finding::RevokeWithoutNewEpoch { folder: log });
        }
    }
    found
}

fn role(team: &Team, person: brain_seal::Id) -> Option<Role> {
    team.people()
        .into_iter()
        .find(|p| p.id == person)
        .map(|p| p.role)
}

/// The team log pulled to its head, and the team it says.
fn current_team(
    state: &State,
    transport: &dyn Transport,
    access: &Access,
    keys: &Keys,
) -> Result<Team> {
    let pulled = log::pull(state, transport, access, keys.org, keys)?;
    state.written(keys.org, &[], Some(pulled.cursor))?;
    let held = log::held(state, keys, keys.org)?;
    held.team
        .ok_or_else(|| anyhow::anyhow!("no team log is held"))
}

/// This computer's id, when it is an owner's: only an owner writes a control entry.
fn mine_as_owner(team: &Team, keys: &Keys) -> Result<brain_seal::Id> {
    let me = keys.device_in_team(team);
    let computer = team
        .computers()
        .into_iter()
        .find(|c| Some(c.device.id) == me);
    match computer {
        Some(c) if role(team, c.person) == Some(Role::Owner) => Ok(c.device.id),
        _ => bail!("only an owner's computer removes"),
    }
}

/// A `Revoke` for each of `devices` that `folder` lists now, from the entries held.
fn revokes(
    state: &State,
    keys: &Keys,
    folder: Id,
    devices: &[brain_seal::Id],
) -> Result<Vec<Op>, SyncError> {
    let held = log::held(state, keys, folder)?;
    let Some(roster) = held.folder else {
        return Ok(Vec::new());
    };
    Ok(roster
        .members()
        .into_iter()
        .filter(|m| devices.contains(&m.device) && !matches!(m.right, Held::Removed { .. }))
        .map(|m| Op::Folder(FolderOp::Revoke { device: m.device }))
        .collect())
}

/// Commits the operations `ops` names from the log as held, pulling and asking again while the
/// log moves on under it. True when the log answered: committed, or nothing left to commit.
fn commit(
    state: &State,
    transport: &dyn Transport,
    access: &Access,
    keys: &Keys,
    log: Id,
    ops: impl Fn() -> Result<Vec<Op>, SyncError>,
) -> bool {
    for _ in 0..TRIES {
        // The log as the relay holds it now; the folder pass applies its files later.
        if log::pull(state, transport, access, log, keys).is_err() {
            return false;
        }
        let ops = match ops() {
            Ok(ops) if ops.is_empty() => return true,
            Ok(ops) => ops,
            Err(_) => return false,
        };
        match log::rotate(state, transport, access, keys, log, ops) {
            Ok(()) => return true,
            Err(SyncError::Conflict) => continue,
            Err(_) => return false,
        }
    }
    false
}
