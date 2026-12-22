//! What every control entry is held to, in a team log and in a folder log alike: its place in the
//! log, its epoch, and the shape of its clear part.

use crate::{Clear, Id, IdentityPublic, Position, Refused, SignedOp, WrapPublic};

pub(super) fn rule<T>(name: &'static str) -> Result<T, Refused> {
    Err(Refused::Rule(name))
}

/// The last entry a state took.
#[derive(Debug, Clone, Copy)]
pub(super) struct Last {
    pub seq: u64,
    pub hash: [u8; 32],
}

impl Last {
    /// Holds if `position` is later in this log. An entry a reader skipped leaves a gap, so the
    /// hash is compared only for the very next one.
    pub fn precedes(&self, position: &Position, org: Id, log: Id) -> Result<(), Refused> {
        let next = self.seq.checked_add(1) == Some(position.seq);
        if (position.org, position.log) != (org, log)
            || position.seq <= self.seq
            || next && position.prev != self.hash
        {
            return rule("position");
        }
        Ok(())
    }
}

/// An entry's epoch is the log's, or for a `NewEpoch` the higher one it starts. A `NewEpoch`, and
/// no other entry, has a back link, and it links the epoch before it.
pub(super) fn epoch(
    current: u32,
    starts: Option<u32>,
    position: &Position,
    clear: &Clear,
) -> Result<(), Refused> {
    let right = match starts {
        Some(new) => new > current && position.epoch == new,
        None => position.epoch == current,
    };
    if !right {
        return rule("epoch");
    }
    let linked = match starts {
        Some(_) => clear.links() == Some(current),
        None => clear.back.is_none(),
    };
    if !linked {
        return rule("back link");
    }
    Ok(())
}

/// Holds only if `op` has the kit's word where it `needs` it: the kit's own signature, or its one
/// approval and no other. An operation that needs none carries none.
pub(super) fn approved(
    op: &SignedOp,
    needs: bool,
    (kit, identity): (Id, &IdentityPublic),
    position: &Position,
    clear: &Clear,
) -> Result<(), Refused> {
    match &op.approvals[..] {
        [] if !needs || op.by == kit => Ok(()),
        [] => rule("kit approval"),
        [one] if needs && op.by != kit && one.by == kit => {
            Ok(op.verify_approval(one, identity, position, clear)?)
        }
        _ => rule("approver"),
    }
}

/// Holds only if a kit the log has listed signed or approved a voiding `NewEpoch`, which is asked
/// before the state it leads to is worked out, or anyone could have a reader do that work.
pub(super) fn void_by_kit<'a>(
    op: &SignedOp,
    kits: impl IntoIterator<Item = (Id, &'a IdentityPublic)>,
    position: &Position,
    clear: &Clear,
) -> Result<(), Refused> {
    for (kit, identity) in kits {
        if op.by == kit {
            return Ok(op.verify(identity, position, clear)?);
        }
        if let Some(approval) = op.approvals.iter().find(|a| a.by == kit) {
            return Ok(op.verify_approval(approval, identity, position, clear)?);
        }
    }
    rule("kit approval")
}

/// Refuses a key that `wrap` would refuse: a computer listed with one would stop every rotation.
pub(super) fn wrap_key(key: &WrapPublic) -> Result<(), Refused> {
    match crate::seal::wrap_key(key) {
        Ok(_) => Ok(()),
        Err(_) => rule("wrap key"),
    }
}

/// An operation a state took, kept so the state before a later one can be worked out again.
#[derive(Debug, Clone)]
pub(super) struct Taken<O> {
    pub op: O,
    pub by: Id,
    pub at: Last,
}

/// What of `log` a void at `position` leaves, which is what came before entry `from`.
pub(super) fn before<'a, O>(
    log: &'a [Taken<O>],
    from: u64,
    position: &Position,
) -> Result<&'a [Taken<O>], Refused> {
    if from < 2 || from > position.seq {
        return rule("void");
    }
    let end = log.partition_point(|taken| taken.at.seq < from);
    Ok(&log[..end])
}

/// One wrap for each new recipient.
pub(super) fn wraps(clear: &Clear, recipients: usize) -> Result<(), Refused> {
    if clear.wraps.len() != recipients {
        return rule("wraps");
    }
    Ok(())
}
