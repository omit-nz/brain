//! The owner pass: each folder log this owner computer administers is brought in step with the
//! team log, one change a commit, and every removal in one.

use brain_seal::{Device, Folder, FolderOp, Held, Member, Op, Role, Team};
use brain_wire::Id;

use super::{
    NOT_ALLOWED, Party, listings, member, owner_computer, read_folder, read_team, store, vouched,
};
use crate::log::{self, ListedBy, Roster, SyncError, TRIES, is_known, is_listed};

/// How many computers one commit lists again. Each is an entry of some 7 KB.
const MOST_RELISTED: usize = 100;

/// One commit the owner pass makes to a folder. With no operation it writes only what the relay
/// holds that the folder does not say, a key that is missing or another list, and the new key a
/// removal cut short left out.
#[derive(PartialEq)]
struct Plan {
    ops: Vec<Op>,
    /// A removal, which rotates the folder's key in the same commit.
    rotate: bool,
    /// Whether the folder lacks a computer or kit of the team's that it can never list.
    lacks: bool,
}

fn grant(device: &Device, right: Held) -> Plan {
    lists(member(device, right))
}

fn lists(member: Member) -> Plan {
    Plan {
        ops: vec![Op::Folder(FolderOp::Grant { member })],
        rotate: false,
        lacks: false,
    }
}

/// What `plan` is made from beside the folder itself.
struct Ours<'a> {
    team: &'a Team,
    /// This computer.
    me: brain_seal::Id,
    /// Who listed each computer.
    listed_by: &'a [ListedBy],
    /// The computers an owner let in, as this computer saw. Only for these does it let another of
    /// the same person's in, or stand once who listed them is an owner no more.
    let_in: &'a [brain_seal::Id],
}

/// What a computer of `person`, whose role is `role`, takes from another of theirs that was let
/// in: no more than that one has there, its end date, and an admin right only for an owner.
fn from_another(
    ours: &Ours<'_>,
    folder: &Folder,
    person: brain_seal::Id,
    role: Role,
) -> Option<(Held, Option<u64>)> {
    let members = folder.members();
    let computers = ours.team.computers();
    let mut others = computers
        .iter()
        .filter(|o| o.confirmed && o.person == person && ours.let_in.contains(&o.device.id));
    others.find_map(|o| {
        let listed = members.iter().find(|m| m.device == o.device.id)?;
        let right = match listed.right {
            Held::Read => Held::Read,
            Held::Admin if role == Role::Owner => Held::Admin,
            Held::Write | Held::Admin => Held::Write,
            Held::Recover | Held::Removed { .. } => return None,
        };
        Some((right, listed.not_after))
    })
}

/// The grant of `device`, which has just joined, where another computer of its person is listed.
/// The next owner pass makes an owner's computer an admin whatever the others have.
fn joined(ours: &Ours<'_>, folder: &Folder, device: brain_seal::Id) -> Plan {
    let members = folder.members();
    let computers = ours.team.computers();
    let people = ours.team.people();
    let listed = members.iter().any(|m| m.device == device);
    let new = computers.iter().find(|c| c.device.id == device);
    let grant = new.filter(|_| !listed).and_then(|c| {
        let role = people.iter().find(|p| p.id == c.person)?.role;
        let (right, not_after) = from_another(ours, folder, c.person, role)?;
        Some(Member {
            not_after,
            ..member(&c.device, right)
        })
    });
    let grant = grant.filter(|m| folder.can_list(m));
    Plan {
        ops: grant
            .map(|member| Op::Folder(FolderOp::Grant { member }))
            .into_iter()
            .collect(),
        rotate: false,
        lacks: false,
    }
}

/// The next commit `folder` needs to match the team. This computer is first made an admin with no
/// end date, since a folder keeps one and the last other may be about to go. The team's kit comes
/// next, as a folder is never without one. Then every computer and kit that is not the team's is
/// revoked, all in one commit: one it let go, and one it never knew, which only a computer that was
/// an admin here can have listed. None is given a key before that, as `log::recipients` holds. Then
/// each owner computer is an admin, and each member's computer never listed is granted where
/// another of that person's was let in, with no more than that one has, and an admin right is
/// lowered to writing. A computer revoked from the folder alone stays out. A grant the folder can
/// never take is left out and holds up nothing: an admin can have listed any key under another id.
fn plan(ours: &Ours<'_>, folder: &Folder) -> Plan {
    let team = ours.team;
    let members = folder.members();
    let held = |id| members.iter().find(|m| m.device == id);
    let lasting = |m: &Member| m.right == Held::Admin && m.not_after.is_none();
    if let Some(me) = held(ours.me).filter(|m| !lasting(m)) {
        return lists(Member {
            right: Held::Admin,
            not_after: None,
            ..me.clone()
        });
    }
    // A computer listed as removed is never granted again: the team read here may be older than
    // the removal, and a relay chooses how old.
    let kit = team.kit();
    let listed = held(kit.id).filter(|m| is_known(team, m));
    let mut lacks = false;
    if held(kit.id).is_none()
        || listed.is_some_and(|m| is_listed(m.right) && m.right != Held::Recover)
    {
        if folder.can_list(&member(kit, Held::Recover)) {
            return grant(kit, Held::Recover);
        }
        lacks = true;
    }
    // Where the team's kit cannot be listed the last recovery key cannot be revoked either. It is
    // given no key, and must not keep the rest here.
    let has_kit = listed.is_some_and(|m| m.right == Held::Recover);
    let ops: Vec<_> = members
        .iter()
        .filter(|m| is_listed(m.right) && !is_known(team, m))
        .filter(|m| has_kit || m.right != Held::Recover)
        .map(|m| Op::Folder(FolderOp::Revoke { device: m.device }))
        .collect();
    if !ops.is_empty() {
        return Plan {
            ops,
            rotate: true,
            lacks,
        };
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
            Some(Role::Owner) if at.is_none_or(|m| is_listed(m.right) && !lasting(m)) => {
                if folder.can_list(&member(&c.device, Held::Admin)) {
                    return grant(&c.device, Held::Admin);
                }
                lacks = true;
            }
            Some(Role::Member) => {
                let theirs = from_another(ours, folder, c.person, Role::Member);
                match (at, theirs) {
                    (None, Some((right, not_after))) => {
                        let new = Member {
                            not_after,
                            ..member(&c.device, right)
                        };
                        if folder.can_list(&new) {
                            return lists(new);
                        }
                        lacks = true;
                    }
                    (Some(m), _) if m.right == Held::Admin => {
                        return lists(Member {
                            right: Held::Write,
                            ..m.clone()
                        });
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    let orphans = members.iter().filter(|m| {
        let theirs = computers.iter().find(|c| c.device.id == m.device);
        is_listed(m.right)
            && theirs.is_some_and(|c| role(c.person) == Some(Role::Member))
            && ours.let_in.contains(&m.device)
            && !vouched(team, ours.listed_by, m.device)
    });
    let again = |m: &Member| Op::Folder(FolderOp::Grant { member: m.clone() });
    Plan {
        ops: orphans.take(MOST_RELISTED).map(again).collect(),
        rotate: false,
        lacks,
    }
}

/// The computers an owner let into `log`, as this computer saw: listed when its person took the
/// folder, or by an owner of the team as it read it then. What an owner let in stays let in once
/// they are one no more, and what they list after that never counts.
fn let_in(
    p: &Party<'_>,
    team: &Team,
    folder: &Folder,
    listed_by: &[ListedBy],
) -> Result<Vec<brain_seal::Id>, SyncError> {
    let log = Id(folder.log());
    let held = p.state.let_in(log).map_err(store)?;
    let mut now = listings(folder, listed_by);
    now.retain(|l| held.contains(l) || vouched(team, listed_by, l.0));
    p.state.set_let_in(log, &now).map_err(store)?;
    Ok(now.into_iter().map(|(device, _)| device).collect())
}

/// Makes each commit `log` needs, at most five times over a log that moved on. A folder that goes
/// on listing a recovery key the team does not know, since nothing can take it out, or that can
/// never list a computer or the kit of the team, is `Refused(403)` once all else is done.
/// The folder's control entries are pulled before the team log, so that the team a plan is made
/// from is no older than what the folder says, and a computer it does not know is not a new one.
pub(crate) fn folder_pass(p: &Party<'_>, log: Id) -> Result<(), SyncError> {
    bring(p, log, &plan)
}

/// Commits to `log` what `plan` says it needs until it needs nothing, as `folder_pass` says.
fn bring(
    p: &Party<'_>,
    log: Id,
    plan: &dyn Fn(&Ours<'_>, &Folder) -> Plan,
) -> Result<(), SyncError> {
    let mut conflicts = 0;
    loop {
        let pull = || log::pull_control(p.state, p.transport, p.access, log, p.keys);
        if pull()? {
            read_team(p)?;
            pull()?;
        }
        let team = read_team(p)?;
        if owner_computer(&team, p.keys).is_none() {
            return Ok(());
        }
        let Some((folder, listed_by)) = read_folder(p.state, p.keys, Some(&team), log) else {
            return Ok(());
        };
        let members = folder.members();
        let mine = p.keys.device_in_folder(&folder);
        let me = members
            .iter()
            .find(|m| Some(m.device) == mine && m.right == Held::Admin);
        let Some(me) = me else {
            return Ok(());
        };
        let ours = Ours {
            team: &team,
            me: me.device,
            listed_by: &listed_by,
            let_in: &let_in(p, &team, &folder, &listed_by)?,
        };
        let wanted = plan(&ours, &folder);
        // The state the commit is chained onto may be newer, and then the team is read again too.
        let make = |roster: &Roster| match roster {
            Roster::Folder(folder) if plan(&ours, folder) == wanted => Ok(wanted.ops.clone()),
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
            Ok(()) if wanted.ops.is_empty() => {
                let ours = |m: &Member| !is_listed(m.right) || is_known(&team, m);
                return if !wanted.lacks && members.iter().all(ours) {
                    Ok(())
                } else {
                    Err(NOT_ALLOWED)
                };
            }
            Ok(()) => {}
            Err(SyncError::Conflict) if conflicts < TRIES => conflicts += 1,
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
            Err(SyncError::Conflict) if conflicts < TRIES => conflicts += 1,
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
    each_folder(p, first, |log| folder_pass(p, log))
}

/// Runs `step` on every folder log held here that has not stopped. One that fails does not stop
/// the others: `first`, or else the first error, is returned once all are done.
fn each_folder(
    p: &Party<'_>,
    mut first: Option<SyncError>,
    step: impl Fn(Id) -> Result<(), SyncError>,
) -> Result<(), SyncError> {
    for log in p.state.logs().map_err(store)? {
        if log == p.keys.org || p.state.stopped(log).map_err(store)?.is_some() {
            continue;
        }
        match step(log) {
            Ok(()) | Err(SyncError::Removed) => {}
            Err(error) => {
                first.get_or_insert(error);
            }
        }
    }
    first.map_or(Ok(()), Err)
}

/// Lists `device`, which has just joined the team, on each folder this computer administers that
/// another computer of its person is on. A folder it may not write is left to the next owner pass.
pub(crate) fn grant_joined(p: &Party<'_>, device: brain_seal::Id) -> Result<(), SyncError> {
    each_folder(p, None, |log| {
        match bring(p, log, &|ours, folder| joined(ours, folder, device)) {
            Err(SyncError::Refused(403)) => Ok(()),
            done => done,
        }
    })
}
