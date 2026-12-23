//! The owner pass: each folder log this owner computer administers is brought in step with the
//! team log, all its removals in one commit and then what it grants, as many as fit in one.

use std::cell::Cell;

use brain_seal::{Device, Folder, FolderOp, Held, MOST_LISTED, Member, Op, Role, Team};
use brain_wire::{AccessState, Id, Right};

use super::{Party, folder_of, member, owner_computer, read_team, store};
use crate::keys::Keys;
use crate::kit::{relay, role};
use crate::log::{self, Roster, SyncError};

/// How many times one log's pass pulls again after the relay says it moved on.
const MOST_CONFLICTS: u32 = 5;

/// The most computers one commit grants a folder to. Each takes about 8 KB of the 2 MB the relay
/// takes at once.
const MOST_GRANTED: usize = 100;

fn is_listed(m: &Member) -> bool {
    !matches!(m.right, Held::Removed { .. })
}

fn grant(device: &Device, right: Held) -> Op {
    Op::Folder(FolderOp::Grant {
        member: member(device, right),
    })
}

/// What `folder` must lose to match `team`: every computer the team let go, the `Admin` of whoever
/// is no longer an owner, a kit that was replaced, which goes when the next is granted, and `gone`.
fn losses(team: &Team, folder: &Folder, gone: &[brain_seal::Id]) -> Vec<FolderOp> {
    let members = folder.members();
    let people = team.people();
    let computers = team.computers();
    let lowered = |m: &Member| {
        let computer = computers.iter().find(|c| c.device.id == m.device)?;
        let person = people.iter().find(|p| p.id == computer.person)?;
        (m.right == Held::Admin && person.role == Role::Member).then_some(&computer.device)
    };
    let mut ops: Vec<_> = members
        .iter()
        .filter(|m| is_listed(m) && m.right != Held::Recover)
        .filter_map(
            |m| match log::let_go(team, m.device) || gone.contains(&m.device) {
                true => Some(FolderOp::Revoke { device: m.device }),
                false => lowered(m).map(|device| FolderOp::Grant {
                    member: member(device, Held::Write),
                }),
            },
        )
        .collect();
    let kit = members.iter().find(|m| m.right == Held::Recover);
    if kit.is_some_and(|kit| log::let_go(team, kit.device)) {
        ops.push(FolderOp::Grant {
            member: member(team.kit(), Held::Recover),
        });
    }
    ops
}

/// Whether `folder` is behind `team` in what only the recovery kit's holder can bring to it.
pub(crate) fn waits_for_kit(team: &Team, folder: &Folder) -> bool {
    let losses = losses(team, folder, &[]);
    losses.iter().any(|op| folder.needs_kit(op))
}

/// The next commit `folder` needs to match `team`, or none. What it must lose goes first, all in
/// one commit, and no key goes to anyone let go before that, as `log::recipients` holds. Then each
/// owner computer is an admin, and each member's computer never listed is granted where another of
/// that person's is listed. A computer revoked from the folder alone stays out. What takes the
/// kit's approval is left to the one who types it, unless the folder's kit is among `kits`. `gone`
/// are taken out besides.
fn plan(team: &Team, folder: &Folder, kits: &[&Keys], gone: &[brain_seal::Id]) -> Option<Vec<Op>> {
    let members = folder.members();
    let held = |id| members.iter().find(|m| m.device == id);
    let kit = members.iter().find(|m| m.right == Held::Recover);
    let typed = kit.is_some_and(|kit| kits.iter().any(|k| k.access_key() == kit.access));
    let ops: Vec<_> = losses(team, folder, gone)
        .into_iter()
        .filter(|op| typed || !folder.needs_kit(op))
        .map(Op::Folder)
        .collect();
    if !ops.is_empty() {
        return Some(ops);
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
    (!grants.is_empty()).then_some(grants)
}

/// Makes each commit `log` needs, at most five times over a log that moved on.
/// The folder's control entries are pulled before the team log, so that the team a plan is made
/// from is no older than what the folder says. `gone` are partners taken out of it besides.
pub(crate) fn folder_pass(
    p: &Party<'_>,
    log: Id,
    kits: &[&Keys],
    gone: &[brain_seal::Id],
) -> Result<(), SyncError> {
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
        if plan(&team, &folder, kits, gone).is_none() {
            return finish_rotation(p, log, folder.epoch());
        }
        // The change is made again on the state the commit is chained onto, which may be newer.
        let make = |roster: &Roster| {
            let Roster::Folder(folder) = roster else {
                return Err(SyncError::Conflict);
            };
            plan(&team, folder, kits, gone).ok_or(SyncError::Conflict)
        };
        let done = log::commit_control(p.state, p.transport, p.access, log, p.keys, kits, &make);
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
    let listed: AccessState = relay(p, log).get("access")?;
    if listed.epoch <= epoch {
        return Ok(());
    }
    // A control commit writes the missing key before it asks what to commit, which is nothing.
    let written = Cell::new(false);
    let nothing = |_: &Roster| {
        written.set(true);
        Err(SyncError::Conflict)
    };
    let done = log::commit_control(p.state, p.transport, p.access, log, p.keys, &[], &nothing);
    match done {
        Err(SyncError::Conflict) if written.get() => Ok(()),
        done => done,
    }
}

/// Brings every folder log this owner computer can write in step with the team log: revokes a
/// computer the team removed, rotating that folder, grants a computer that is missing, makes each
/// owner's an admin, all but what takes the kit's approval: a folder that waits for it is noted for
/// `status`. A member's computer does nothing. One folder that fails does not stop the others: the
/// first error is returned once all are done.
pub fn owner_pass(p: &Party<'_>) -> Result<(), SyncError> {
    let team = read_team(p)?;
    if owner_computer(&team, p.keys).is_none() {
        return Ok(());
    }
    let mut first = None;
    match note_kept(p) {
        // The relay takes no change of rights from this computer.
        Ok(kept) if kept.contains(&p.keys.access_key()) => return Ok(()),
        Ok(_) => {}
        Err(error) => first = Some(error),
    }
    for log in p.state.logs().map_err(store)? {
        if log == p.keys.org || p.state.stopped(log).map_err(store)?.is_some() {
            continue;
        }
        match folder_pass(p, log, &[], &[]) {
            Ok(()) => drop(note_waiting(p, log)?),
            Err(SyncError::Removed) => {}
            Err(error) => {
                first.get_or_insert(error);
            }
        }
    }
    first.map_or(Ok(()), Err)
}

/// Reads the team's rows back and gives the confirmed computers of owners, by access key, that the
/// relay does not list as an owner's, and notes for `status` how many. It keeps one that `/owners`
/// once lowered as a reader, whatever a commit says, and only the recovery kit changes that. So
/// everything that lists an owner's computer does this.
pub(crate) fn note_kept(p: &Party<'_>) -> Result<Vec<[u8; 32]>, SyncError> {
    let team = read_team(p)?;
    let kept = match relay(p, p.keys.org).get::<AccessState>("access") {
        Ok(listed) => {
            let is_admin = |key| {
                let mut rows = listed.keys.iter();
                rows.any(|l| l.key == key && l.right == Right::Admin)
            };
            let owners = team
                .computers()
                .into_iter()
                .filter(|c| c.confirmed && role(&team, c.person) == Some(Role::Owner));
            let keys = owners.map(|c| c.device.access);
            keys.filter(|key| !is_admin(*key)).collect()
        }
        // Only an owner's computer is told: this one is itself kept as a reader.
        Err(SyncError::Refused(403)) if owner_computer(&team, p.keys).is_some() => {
            vec![p.keys.access_key()]
        }
        Err(error) => return Err(error),
    };
    p.state.set_kept_owners(kept.len()).map_err(store)?;
    Ok(kept)
}

/// Notes for `status` whether `log` waits for the kit, as the logs held here say, and says so.
pub(crate) fn note_waiting(p: &Party<'_>, log: Id) -> Result<bool, SyncError> {
    let team = log::team(p.state, p.keys)?.ok_or(SyncError::Conflict)?;
    let folder = folder_of(p.state, p.keys, Some(&team), log);
    let waits = folder.is_some_and(|folder| waits_for_kit(&team, &folder));
    p.state.set_waits_for_kit(log, waits).map_err(store)?;
    Ok(waits)
}
