//! The owner pass: each folder log this owner computer administers is brought in step with the
//! team log, all its removals in one commit and then what it grants, as many as fit in one.

use std::cell::Cell;

use brain_seal::{Device, Folder, FolderOp, Held, MOST_LISTED, Member, Op, Role, Team};
use brain_wire::{AccessState, Id};

use super::{Party, folder_of, member, owner_computer, read_team, store};
use crate::log::{self, Relay, Roster, SyncError};

/// How many times one log's pass pulls again after the relay says it moved on.
const MOST_CONFLICTS: u32 = 5;

/// The most computers one commit grants a folder to. Each takes about 8 KB of the 2 MB the relay
/// takes at once.
const MOST_GRANTED: usize = 100;

/// One commit the owner pass makes to a folder.
struct Plan {
    ops: Vec<Op>,
    /// A removal, which rotates the folder's key in the same commit.
    rotate: bool,
}

fn is_listed(m: &Member) -> bool {
    !matches!(m.right, Held::Removed { .. })
}

fn grant(device: &Device, right: Held) -> Op {
    Op::Folder(FolderOp::Grant {
        member: member(device, right),
    })
}

/// The next commit `folder` needs to match `team`, or none. Every computer the team let go is
/// revoked first, all in one commit; no key goes to any of them before that, as `log::recipients`
/// holds. Then each owner computer is an admin, and each member's computer never listed is granted
/// where another of that person's is listed. A computer revoked from the folder alone stays out.
/// What takes the kit's approval, the team's new kit and an admin's right among it, is left to the
/// one who types it.
fn plan(team: &Team, folder: &Folder) -> Option<Plan> {
    let members = folder.members();
    let held = |id| members.iter().find(|m| m.device == id);
    // The kit goes when the next is granted.
    let ops: Vec<_> = members
        .iter()
        .filter(|m| is_listed(m) && m.right != Held::Recover)
        .filter(|m| log::let_go(team, m.device))
        .map(|m| FolderOp::Revoke { device: m.device })
        .filter(|revoke| !folder.needs_kit(revoke))
        .map(Op::Folder)
        .collect();
    if !ops.is_empty() {
        return Some(Plan { ops, rotate: true });
    }
    let people = team.people();
    let role = |person| people.iter().find(|p| p.id == person).map(|p| p.role);
    let computers: Vec<_> = team
        .computers()
        .into_iter()
        .filter(|c| c.confirmed)
        .collect();
    let mut grants = Vec::new();
    for c in &computers {
        let at = held(c.device.id);
        match role(c.person) {
            // One listed as removed is never granted again: the team read here may be older than
            // the removal, and a relay chooses how old.
            Some(Role::Owner) if at.is_none_or(|m| is_listed(m) && m.right != Held::Admin) => {
                grants.push(grant(&c.device, Held::Admin));
            }
            Some(Role::Member) => {
                let theirs_listed = computers.iter().any(|o| {
                    o.person == c.person
                        && o.device.id != c.device.id
                        && held(o.device.id).is_some_and(is_listed)
                });
                if at.is_none() && theirs_listed {
                    grants.push(grant(&c.device, Held::Write));
                }
            }
            _ => {}
        }
    }
    // One past what a folder lists is refused alone, and holds back none before it.
    let listed = members.iter().filter(|m| is_listed(m)).count();
    grants.truncate(MOST_LISTED.saturating_sub(listed).clamp(1, MOST_GRANTED));
    (!grants.is_empty()).then_some(Plan {
        ops: grants,
        rotate: false,
    })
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
/// owner's an admin, all but what takes the kit's approval. A member's computer does nothing. One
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
