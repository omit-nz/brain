//! Removing a computer from the team, or a person from one folder: each a commit that revokes,
//! rotates the key and cuts the access list, safe to repeat from where it was cut short.

use std::cell::Cell;

use anyhow::{Result, bail};
use brain_seal::{Folder, FolderOp, Held, Op, Proposable, Role, Team, TeamOp};
use brain_wire::Id;

use crate::keys::{Access, Keys};
use crate::log::{self, Roster, SyncError};
use crate::state::State;
use crate::team::{Party, folder_of, folder_pass, owner_computer, read_team};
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
/// (1) The team log gets `RemoveDevice`, with an access list that has the device's key `Removed`
/// and the relay's epoch raised in the same commit, then the `NewEpoch`. The intent is then in the
/// team log, and this call made again by any owner finishes from it. (2) The owner pass's own step
/// brings each folder log held here in step: a `Revoke` and a `NewEpoch` the same way. A log that
/// did not answer is `waiting`; the removal is done only when none is.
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
    let p = Party {
        transport,
        state,
        access,
        keys,
    };
    let team = read_team(&p)?;
    let Some(mine) = owner_computer(&team, keys) else {
        bail!("only an owner's computer removes");
    };
    if !team.removed().iter().any(|r| r.device == device.0) {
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
    }
    let mut removal = Removal {
        done: Vec::new(),
        waiting: Vec::new(),
    };
    // Asked again of a removal already in the log, this finishes a rotation cut short.
    let team_log = commit(&p, keys.org, &|roster| match roster {
        Roster::Team(team) if team.computers().iter().any(|c| c.device.id == device.0) => {
            Some(Op::Team(TeamOp::Change(Proposable::RemoveDevice {
                device: device.0,
            })))
        }
        _ => None,
    });
    if !team_log {
        removal.waiting.push(keys.org);
        return Ok(removal);
    }
    removal.done.push(keys.org);
    let team = log::team(state, keys)?;
    for folder in state.logs()?.into_iter().filter(|log| *log != keys.org) {
        let passed = folder_pass(&p, folder).is_ok();
        let gone = folder_of(state, keys, team.as_ref(), folder)
            .is_some_and(|roster| listed(&roster, &[device.0]).is_none());
        match passed && gone {
            true => removal.done.push(folder),
            false => removal.waiting.push(folder),
        }
    }
    Ok(removal)
}

/// Removes every computer of `person` from `folder`, a commit each, which rotates its key. Refused
/// for an owner, who holds every folder; a demotion is a change of role first.
pub fn remove_from_folder(
    state: &State,
    transport: &dyn Transport,
    access: &Access,
    keys: &Keys,
    person: Id,
    folder: Id,
) -> Result<Removal> {
    let p = Party {
        transport,
        state,
        access,
        keys,
    };
    let team = read_team(&p)?;
    if owner_computer(&team, keys).is_none() {
        bail!("only an owner's computer removes");
    }
    match role(&team, person.0) {
        None => bail!("the team lists no person {}", person.hex()),
        Some(Role::Owner) => bail!("an owner holds every folder"),
        Some(Role::Member) => {}
    }
    let removed = team.removed();
    let theirs: Vec<brain_seal::Id> = team
        .computers()
        .iter()
        .filter(|c| c.person == person.0)
        .map(|c| c.device.id)
        .chain(
            removed
                .iter()
                .filter(|r| r.person == person.0)
                .map(|r| r.device),
        )
        .collect();
    let answered = commit(&p, folder, &|roster| match roster {
        Roster::Folder(folder) => {
            listed(folder, &theirs).map(|device| Op::Folder(FolderOp::Revoke { device }))
        }
        Roster::Team(_) => None,
    });
    let (done, waiting) = match answered {
        true => (vec![folder], Vec::new()),
        false => (Vec::new(), vec![folder]),
    };
    Ok(Removal { done, waiting })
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

/// The first of `devices` that `folder` still lists.
fn listed(folder: &Folder, devices: &[brain_seal::Id]) -> Option<brain_seal::Id> {
    let listed = |m: &brain_seal::Member| !matches!(m.right, Held::Removed { .. });
    let mut members = folder.members().into_iter();
    members
        .find(|m| devices.contains(&m.device) && listed(m))
        .map(|m| m.device)
}

/// Commits each operation `next` names of the log as it stands, a rotation with each, until it
/// names none. True when the log answered: committed, or nothing left to commit.
fn commit(p: &Party<'_>, log: Id, next: &dyn Fn(&Roster) -> Option<Op>) -> bool {
    let mut conflicts = 0;
    loop {
        if log::pull_control(p.state, p.transport, p.access, log, p.keys).is_err() {
            return false;
        }
        let none_left = Cell::new(false);
        let make = |roster: &Roster| match next(roster) {
            Some(op) => Ok((op, Vec::new())),
            None => {
                none_left.set(true);
                Err(SyncError::Conflict)
            }
        };
        let sent = log::commit_control(p.state, p.transport, p.access, log, p.keys, true, &make);
        match sent {
            Ok(_) => {}
            Err(SyncError::Conflict) if none_left.get() => return true,
            Err(SyncError::Conflict) if conflicts < TRIES => conflicts += 1,
            Err(_) => return false,
        }
    }
}
