//! The owner pass: each folder log this owner computer administers is brought in step with the
//! team log, one change a commit, and every removal in one.

use std::cell::Cell;

use brain_seal::{Device, Folder, FolderOp, Held, Member, Op, Role, Team, WrapPublic};
use brain_wire::{AccessState, Id};

use super::{Party, folder_of, member, owner_computer, read_team, store};
use crate::log::{self, Relay, Roster, SyncError};

/// How many times one log's pass pulls again after the relay says it moved on.
const MOST_CONFLICTS: u32 = 5;

/// One commit the owner pass makes to a folder.
struct Plan {
    /// Each operation with who is new to the folder's key by it.
    ops: Vec<(Op, Vec<WrapPublic>)>,
    /// A removal, which rotates the folder's key in the same commit.
    rotate: bool,
}

fn is_listed(m: &Member) -> bool {
    !matches!(m.right, Held::Removed { .. })
}

fn grant(device: &Device, right: Held, held: Option<&Member>) -> Plan {
    let new = !held.is_some_and(is_listed);
    let op = FolderOp::Grant {
        member: member(device, right),
    };
    let to = if new {
        vec![device.wrap.clone()]
    } else {
        Vec::new()
    };
    Plan {
        ops: vec![(Op::Folder(op), to)],
        rotate: false,
    }
}

/// The next commit `folder` needs to match `team`, or none. Removed computers go first, all in one
/// so that none of them is given the key that shuts out another, then the team's kit, then each
/// owner computer as an admin, then each member's computer: one never listed is granted where
/// another of that person's is listed, and an admin right is lowered to writing. A computer revoked
/// from the folder alone stays out.
fn plan(team: &Team, folder: &Folder) -> Option<Plan> {
    let members = folder.members();
    let held = |id| members.iter().find(|m| m.device == id);
    let removed = team.removed();
    let revoke = |gone: &dyn Fn(&Member) -> bool| {
        let gone = members.iter().filter(|m| is_listed(m) && gone(m));
        let ops: Vec<_> = gone
            .map(|m| {
                (
                    Op::Folder(FolderOp::Revoke { device: m.device }),
                    Vec::new(),
                )
            })
            .collect();
        (!ops.is_empty()).then_some(Plan { ops, rotate: true })
    };
    if let Some(plan) = revoke(&|m| removed.iter().any(|r| r.device == m.device)) {
        return Some(plan);
    }
    // A computer listed as removed is never granted again: the team read here may be older than
    // the removal, and a relay chooses how old.
    let kit = team.kit();
    let listed = held(kit.id);
    if listed.is_none_or(|m| is_listed(m) && m.right != Held::Recover) {
        return Some(grant(kit, Held::Recover, listed));
    }
    // Only a kit the team replaced goes: one it has not heard of yet may be newer than its view.
    let retired = team.retired();
    let old_kit =
        |m: &Member| m.right == Held::Recover && retired.iter().any(|old| old.id == m.device);
    if let Some(plan) = revoke(&old_kit) {
        return Some(plan);
    }
    let people = team.people();
    let role = |person| people.iter().find(|p| p.id == person).map(|p| p.role);
    let computers: Vec<_> = team
        .computers()
        .into_iter()
        .filter(|c| c.confirmed)
        .collect();
    for c in &computers {
        let at = held(c.device.id);
        match role(c.person) {
            Some(Role::Owner) if at.is_none_or(|m| is_listed(m) && m.right != Held::Admin) => {
                return Some(grant(&c.device, Held::Admin, at));
            }
            Some(Role::Member) => {
                let theirs_listed = computers.iter().any(|o| {
                    o.person == c.person
                        && o.device.id != c.device.id
                        && held(o.device.id).is_some_and(is_listed)
                });
                match at {
                    None if theirs_listed => return Some(grant(&c.device, Held::Write, None)),
                    Some(m) if m.right == Held::Admin => {
                        return Some(grant(&c.device, Held::Write, Some(m)));
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    None
}

/// Makes each commit `log` needs, at most five times over a log that moved on.
/// The folder's control entries are pulled before the team log, so that the team a plan is made
/// from is no older than what the folder says.
pub(crate) fn folder_pass(p: &Party<'_>, log: Id) -> Result<(), SyncError> {
    let mut conflicts = 0;
    loop {
        let pull = || log::pull_control(p.state, p.transport, p.access, log, p.keys);
        let held = pull()?;
        let team = read_team(p)?;
        if held {
            pull()?;
        }
        let Some(folder) = folder_of(p.state, p.keys, Some(&team), log) else {
            return Ok(());
        };
        let mine = p.keys.device_in_folder(&folder);
        let admin = folder
            .members()
            .iter()
            .any(|m| Some(m.device) == mine && m.right == Held::Admin);
        if !admin {
            return Ok(());
        }
        let Some(wanted) = plan(&team, &folder) else {
            return finish_rotation(p, log, folder.epoch());
        };
        // The change is made again on the state the commit is chained onto, which may be newer.
        let make = |roster: &Roster| {
            let Roster::Folder(folder) = roster else {
                return Err(SyncError::Conflict);
            };
            match plan(&team, folder) {
                Some(plan) if plan.rotate == wanted.rotate => Ok(plan.ops),
                _ => Err(SyncError::Conflict),
            }
        };
        let done = log::commit_control(
            p.state,
            p.transport,
            p.access,
            log,
            p.keys,
            wanted.rotate,
            &make,
        );
        match done {
            Ok(_) => {}
            Err(SyncError::Conflict) if conflicts < MOST_CONFLICTS => conflicts += 1,
            Err(error) => return Err(error),
        }
    }
}

/// An epoch the relay was raised to and the log does not say, as an access list written alone
/// leaves it: every push is refused until an admin writes the new key.
fn finish_rotation(p: &Party<'_>, log: Id, epoch: u32) -> Result<(), SyncError> {
    let relay = Relay {
        transport: p.transport,
        access: p.access,
        org: p.keys.org,
        log,
    };
    let listed: AccessState = relay.get("access")?;
    if listed.epoch <= epoch {
        return Ok(());
    }
    // A control commit writes the missing key before it asks what to commit, which is nothing.
    let written = Cell::new(false);
    let nothing = |_: &Roster| {
        written.set(true);
        Err(SyncError::Conflict)
    };
    let done = log::commit_control(p.state, p.transport, p.access, log, p.keys, false, &nothing);
    match done {
        Err(SyncError::Conflict) if written.get() => Ok(()),
        done => done,
    }
}

/// Brings every folder log this owner computer can write in step with the team log: revokes a
/// computer the team removed, rotating that folder, grants a computer that is missing, makes each
/// right match the person's role, and lists the team's kit. A member's computer does nothing. One
/// folder that fails does not stop the others: the first error is returned once all are done.
pub fn owner_pass(p: &Party<'_>) -> Result<(), SyncError> {
    let team = read_team(p)?;
    if owner_computer(&team, p.keys).is_none() {
        return Ok(());
    }
    let mut first = None;
    for log in p.state.logs().map_err(store)? {
        if log == p.keys.org || p.state.stopped(log).map_err(store)?.is_some() {
            continue;
        }
        match folder_pass(p, log) {
            Ok(()) | Err(SyncError::Removed) => {}
            Err(error) => {
                first.get_or_insert(error);
            }
        }
    }
    first.map_or(Ok(()), Err)
}
