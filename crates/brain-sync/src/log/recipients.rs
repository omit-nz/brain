//! Who is given an epoch key. Every commit that wraps one asks here, so that none, new or missing,
//! goes to a computer or a kit the team log says is removed or replaced.

use brain_seal::{Device, FolderOp, Held, Op, Proposable, Team, TeamOp, WrapPublic};

use super::SyncError;
use super::replay::Roster;

/// Whether `team` has let `device` go: a computer it removed, or a kit it replaced. One it has not
/// heard of is not: a kit may be newer than the team as read here.
pub(crate) fn let_go(team: &Team, device: brain_seal::Id) -> bool {
    team.retired().iter().any(|old| old.id == device)
}

/// The wrap keys `op` gives its epoch's key to, made on a log in the state `roster`, none for its
/// first entry. `team` is the team log as read last, none on the team log itself, which lists no
/// one it let go, and for a partner, who cannot read it.
///
/// Readers hold a `NewEpoch` to one wrap for each member the folder lists, and a wrap names no one.
/// So the place of a member let go, and not yet revoked, is filled with a second wrap to a member
/// who is given the key anyway.
pub(crate) fn recipients(
    op: &Op,
    roster: Option<&Roster>,
    team: Option<&Team>,
) -> Result<Vec<WrapPublic>, SyncError> {
    let gone = |device| team.is_some_and(|team| let_go(team, device));
    let to: Vec<(brain_seal::Id, WrapPublic)> = match (op, roster) {
        (
            Op::Team(TeamOp::Genesis {
                recovery, first, ..
            }),
            None,
        ) => {
            vec![of(recovery), of(first)]
        }
        (
            Op::Team(TeamOp::Change(
                Proposable::AddDevice { device, .. } | Proposable::ReplaceRecovery { device },
            )),
            _,
        ) => vec![of(device)],
        (Op::Team(TeamOp::NewEpoch { .. }), Some(Roster::Team(team))) => {
            let computers = team.computers();
            let computers = computers.iter().map(|c| of(&c.device));
            computers.chain([of(team.kit())]).collect()
        }
        (Op::Folder(FolderOp::Create { members, .. }), None) => {
            members.iter().map(|m| (m.device, m.wrap.clone())).collect()
        }
        (Op::Folder(FolderOp::Grant { member }), Some(Roster::Folder(folder))) => {
            let members = folder.members();
            let mut listed = members.iter().filter(|m| is_listed(m.right));
            // One listed has the key already.
            match listed.any(|m| m.device == member.device) {
                true => Vec::new(),
                false => vec![(member.device, member.wrap.clone())],
            }
        }
        (Op::Folder(FolderOp::NewEpoch { .. }), Some(Roster::Folder(folder))) => {
            let members = folder.members().into_iter();
            let listed: Vec<_> = members
                .filter(|m| is_listed(m.right))
                .map(|m| (m.device, m.wrap))
                .collect();
            let kept = listed.iter().find(|(device, _)| !gone(*device));
            let kept = kept.ok_or(SyncError::Refused(403))?.clone();
            let fill = |to: (_, _)| if gone(to.0) { kept.clone() } else { to };
            listed.into_iter().map(fill).collect()
        }
        _ => Vec::new(),
    };
    if to.iter().any(|(device, _)| gone(*device)) {
        return Err(SyncError::Refused(403));
    }
    Ok(to.into_iter().map(|(_, wrap)| wrap).collect())
}

fn of(device: &Device) -> (brain_seal::Id, WrapPublic) {
    (device.id, device.wrap.clone())
}

pub(super) fn is_listed(right: Held) -> bool {
    !matches!(right, Held::Removed { .. })
}
