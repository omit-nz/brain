//! The owner pass: each folder log this owner computer administers is brought in step with the
//! team log, one change a commit, and every removal in one.

use brain_seal::{Device, Folder, FolderOp, Held, Member, Op, Role, Team};
use brain_wire::Id;

use super::{Party, folder_of, member, owner_computer, read_team, store};
use crate::log::{self, Roster, SyncError};

/// How many times one log's pass pulls again after the relay says it moved on.
const MOST_CONFLICTS: u32 = 5;

/// One commit the owner pass makes to a folder. With no operation it writes only what the relay
/// holds that the folder does not say, a key that is missing or another list, and the new key a
/// removal cut short left out.
#[derive(PartialEq)]
struct Plan {
    ops: Vec<Op>,
    /// A removal, which rotates the folder's key in the same commit.
    rotate: bool,
}

fn is_listed(m: &Member) -> bool {
    !matches!(m.right, Held::Removed { .. })
}

/// Whether `m` is a computer or the kit of `team`, by its keys too. The kit's id is enough: a
/// folder must keep one, and only another kit can take the place of that id.
fn is_known(team: &Team, m: &Member) -> bool {
    let same = |d: &Device| {
        (d.id, &d.identity, &d.wrap, d.access) == (m.device, &m.identity, &m.wrap, m.access)
    };
    m.device == team.kit().id || team.computers().iter().any(|c| same(&c.device))
}

fn grant(device: &Device, right: Held) -> Plan {
    lists(member(device, right))
}

fn lists(member: Member) -> Plan {
    Plan {
        ops: vec![Op::Folder(FolderOp::Grant { member })],
        rotate: false,
    }
}

/// The next commit `folder` needs to match `team`. The team's kit is granted first, as a folder is
/// never without one. Then every computer and kit that is not the team's is revoked, all in one
/// commit: one it let go, which is given no key before that, as `log::recipients` holds, and one it
/// never knew, which only a computer that was an admin here can have listed. Then each owner
/// computer is an admin, and each member's computer never listed is granted where another of that
/// person's is listed, with no more than that one has, and an admin right is lowered to writing.
/// A computer revoked from the folder alone stays out.
fn plan(team: &Team, folder: &Folder) -> Plan {
    let members = folder.members();
    let held = |id| members.iter().find(|m| m.device == id);
    // A computer listed as removed is never granted again: the team read here may be older than
    // the removal, and a relay chooses how old.
    let kit = team.kit();
    let listed = held(kit.id);
    if listed.is_none_or(|m| is_listed(m) && m.right != Held::Recover) {
        return grant(kit, Held::Recover);
    }
    let revoke = |m: &Member| Op::Folder(FolderOp::Revoke { device: m.device });
    let ops: Vec<_> = members
        .iter()
        .filter(|m| is_listed(m) && !is_known(team, m))
        .map(revoke)
        .collect();
    if !ops.is_empty() {
        return Plan { ops, rotate: true };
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
                return grant(&c.device, Held::Admin);
            }
            Some(Role::Member) => {
                let mut others = computers
                    .iter()
                    .filter(|o| o.person == c.person && o.device.id != c.device.id);
                let theirs = others.find_map(|o| held(o.device.id).filter(|m| is_listed(m)));
                match (at, theirs) {
                    (None, Some(theirs)) => {
                        let right = match theirs.right {
                            Held::Read => Held::Read,
                            _ => Held::Write,
                        };
                        return lists(Member {
                            not_after: theirs.not_after,
                            ..member(&c.device, right)
                        });
                    }
                    (Some(m), _) if m.right == Held::Admin => {
                        return grant(&c.device, Held::Write);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    Plan {
        ops: Vec::new(),
        rotate: false,
    }
}

/// Makes each commit `log` needs, at most five times over a log that moved on.
/// The folder's control entries are pulled before the team log, so that the team a plan is made
/// from is no older than what the folder says, and a computer it does not know is not a new one.
pub(crate) fn folder_pass(p: &Party<'_>, log: Id) -> Result<(), SyncError> {
    let mut conflicts = 0;
    loop {
        let pull = || log::pull_control(p.state, p.transport, p.access, log, p.keys);
        if pull()? {
            read_team(p)?;
            pull()?;
        }
        let team = read_team(p)?;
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
        let wanted = plan(&team, &folder);
        // The state the commit is chained onto may be newer, and then the team is read again too.
        let make = |roster: &Roster| match roster {
            Roster::Folder(folder) if plan(&team, folder) == wanted => Ok(wanted.ops.clone()),
            _ => Err(SyncError::Conflict),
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
            Ok(()) if wanted.ops.is_empty() => return Ok(()),
            Ok(()) => {}
            Err(SyncError::Conflict) if conflicts < MOST_CONFLICTS => conflicts += 1,
            Err(error) => return Err(error),
        }
    }
}

/// Writes the new key a removal cut short left out of the team log, at most five times over a log
/// that moved on, and nothing once another owner has written it.
fn team_pass(p: &Party<'_>) -> Result<(), SyncError> {
    let none = |_: &Roster| Ok(Vec::new());
    let org = p.keys.org;
    let mut conflicts = 0;
    while read_team(p)?.left_in_epoch() {
        match log::commit_control(p.state, p.transport, p.access, org, p.keys, false, &none) {
            Err(SyncError::Conflict) if conflicts < MOST_CONFLICTS => conflicts += 1,
            done => return done,
        }
    }
    Ok(())
}

/// Brings every folder log this owner computer can write in step with the team log: revokes a
/// computer the team removed or never knew, rotating that folder, grants a computer that is
/// missing, makes each right match the person's role, and lists the team's kit. A member's
/// computer does nothing. A removal a relay cut short, there or on the team log, is given its new
/// key. One folder that fails does not stop the others: the first error is
/// returned once all are done.
pub fn owner_pass(p: &Party<'_>) -> Result<(), SyncError> {
    let team = read_team(p)?;
    if owner_computer(&team, p.keys).is_none() {
        return Ok(());
    }
    let mut first = None;
    if team.left_in_epoch() {
        first = team_pass(p).err();
    }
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
