//! Who is given an epoch key. Every commit that wraps one asks here, so that none, new or missing,
//! goes to a computer or a kit the team log does not list.

use brain_seal::{Device, FolderOp, Held, Member, Op, Proposable, Team, TeamOp, WrapPublic};

use super::SyncError;
use super::replay::Roster;

/// Whether `team` has let `device` go: a computer it removed, or a kit it replaced. One it has not
/// heard of is not: a kit may be newer than the team as read here.
pub(crate) fn let_go(team: &Team, device: brain_seal::Id) -> bool {
    team.retired().iter().any(|old| old.id == device)
}

/// Whether `m` is a computer or the kit of `team` now, by its keys too: a folder's admin can list
/// any keys under any id.
pub(crate) fn is_known(team: &Team, m: &Member) -> bool {
    let same = |d: &Device| {
        (d.id, &d.identity, &d.wrap, d.access) == (m.device, &m.identity, &m.wrap, m.access)
    };
    same(team.kit()) || team.computers().iter().any(|c| same(&c.device))
}

/// The wrap keys `op` gives its epoch's key to, made on a log in the state `roster`, none for its
/// first entry. `team` is the team log as read last, none on the team log itself, which lists no
/// one it let go, and for a partner, who cannot read it.
///
/// Readers hold a `NewEpoch` to one wrap for each member the folder lists, and a wrap names no one.
/// So the place of a member the team does not list, and the folder still does, is filled with a
/// second wrap to a member who is given the key anyway.
pub(crate) fn recipients(
    op: &Op,
    roster: Option<&Roster>,
    team: Option<&Team>,
) -> Result<Vec<WrapPublic>, SyncError> {
    let known = |m: &Member| team.is_none_or(|team| is_known(team, m));
    let refused = SyncError::Refused(403);
    let to = match (op, roster) {
        (
            Op::Team(TeamOp::Genesis {
                recovery, first, ..
            }),
            None,
        ) => vec![recovery.wrap.clone(), first.wrap.clone()],
        (
            Op::Team(TeamOp::Change(
                Proposable::AddDevice { device, .. } | Proposable::ReplaceRecovery { device },
            )),
            _,
        ) => vec![device.wrap.clone()],
        (Op::Team(TeamOp::NewEpoch { .. }), Some(Roster::Team(team))) => {
            let computers = team.computers().into_iter().map(|c| c.device.wrap);
            computers.chain([team.kit().wrap.clone()]).collect()
        }
        (Op::Folder(FolderOp::Create { members, .. }), None) => {
            if !members.iter().all(known) {
                return Err(refused);
            }
            members.iter().map(|m| m.wrap.clone()).collect()
        }
        (Op::Folder(FolderOp::Grant { member }), Some(Roster::Folder(folder))) => {
            let members = folder.members();
            let mut listed = members.iter().filter(|m| is_listed(m.right));
            // One listed has the key already.
            match listed.any(|m| m.device == member.device) {
                true => Vec::new(),
                false if known(member) => vec![member.wrap.clone()],
                false => return Err(refused),
            }
        }
        (Op::Folder(FolderOp::NewEpoch { .. }), Some(Roster::Folder(folder))) => {
            let mut listed = folder.members();
            listed.retain(|m| is_listed(m.right));
            let kept = listed
                .iter()
                .find(|m| known(m))
                .ok_or(refused)?
                .wrap
                .clone();
            let fill = |m: &Member| {
                if known(m) {
                    m.wrap.clone()
                } else {
                    kept.clone()
                }
            };
            listed.iter().map(fill).collect()
        }
        _ => Vec::new(),
    };
    Ok(to)
}

pub(crate) fn is_listed(right: Held) -> bool {
    !matches!(right, Held::Removed { .. })
}
