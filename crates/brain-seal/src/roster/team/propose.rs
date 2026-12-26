//! What waits for a second owner's yes: asked, approved or withdrawn whole.

use super::{Proposal, Signer, Team};
use crate::roster::check::rule;
use crate::roster::{Proposable, Role, TeamOp};
use crate::{Id, Refused};

/// The most changes one proposal holds, and the most one computer has pending. Every reader tries
/// each pending change again after every entry, so neither is left to the writer.
const MOST_OPS: usize = 32;
const MOST_PENDING: usize = 8;

impl Team {
    /// Holds a set of changes for a second yes, if every one could be made now.
    pub(super) fn propose(
        &mut self,
        by: Id,
        ops: &[Proposable],
        seq: u64,
        hash: [u8; 32],
    ) -> Result<usize, Refused> {
        let pending = self.pending.iter().filter(|p| p.by == by).count();
        if ops.is_empty() || ops.len() > MOST_OPS || pending >= MOST_PENDING {
            return rule("proposal");
        }
        let mut trial = self.clone();
        for op in ops {
            trial.change(op, Some(by), seq)?;
        }
        self.pending.push(Proposal {
            hash,
            by,
            ops: ops.to_vec(),
        });
        Ok(0)
    }

    /// Makes the changes of each proposal named, for an owner who is neither its proposer nor a
    /// subject of it, or for the recovery kit where the team has no such owner. `op` names them.
    pub(super) fn approve(
        &mut self,
        (by, author): (Id, [u8; 32]),
        op: &TeamOp,
        hashes: &[[u8; 32]],
        seq: u64,
    ) -> Result<usize, Refused> {
        let mut recipients = 0;
        // Each is judged as if it had an entry of its own: one made before it may have taken the
        // right of its proposer, its signer or its sender, or made an owner who can say yes where
        // the kit was to.
        for proposal in &self.named(hashes)? {
            let signer = self.allowed(op, by, author)?;
            if !self.stands(proposal) {
                return rule("proposal");
            }
            let may = match signer {
                Signer::Owner { person, .. } => self.may_approve(person, proposal),
                Signer::Kit => !self.computers.iter().any(|c| {
                    c.confirmed
                        && self.role(c.person) == Some(Role::Owner)
                        && self.may_approve(c.person, proposal)
                }),
                Signer::Member => false,
            };
            if !may {
                return rule("approver");
            }
            for op in &proposal.ops {
                recipients += self.change(op, Some(proposal.by), seq)?;
            }
        }
        self.pending.retain(|p| !hashes.contains(&p.hash));
        Ok(recipients)
    }

    /// Drops proposals, for their proposer or for an owner they are not about.
    pub(super) fn withdraw(
        &mut self,
        signer: Signer,
        hashes: &[[u8; 32]],
    ) -> Result<usize, Refused> {
        let Signer::Owner { person, .. } = signer else {
            return rule("withdrawer");
        };
        for proposal in self.named(hashes)? {
            if self.person_of(proposal.by) != Some(person) && self.is_about(&proposal, person) {
                return rule("withdrawer");
            }
        }
        self.pending.retain(|p| !hashes.contains(&p.hash));
        Ok(0)
    }

    /// Drops every proposal holding a change that can no longer be made, and every one whose
    /// proposer is no longer an owner's computer: it asks with an authority it has lost.
    pub(super) fn lapse(&mut self, seq: u64) {
        let pending = std::mem::take(&mut self.pending);
        let kept = pending
            .into_iter()
            .filter(|proposal| {
                if !self.stands(proposal) {
                    return false;
                }
                let mut trial = self.clone();
                proposal
                    .ops
                    .iter()
                    .all(|op| trial.change(op, Some(proposal.by), seq).is_ok())
            })
            .collect();
        self.pending = kept;
    }

    /// The pending proposals of `hashes`, each named once.
    fn named(&self, hashes: &[[u8; 32]]) -> Result<Vec<Proposal>, Refused> {
        let mut named = Vec::new();
        for (at, hash) in hashes.iter().enumerate() {
            match self.pending.iter().find(|p| p.hash == *hash) {
                Some(proposal) if !hashes[..at].contains(hash) => named.push(proposal.clone()),
                _ => return rule("proposal"),
            }
        }
        if named.is_empty() {
            return rule("proposal");
        }
        Ok(named)
    }

    /// Whether its proposer is still an owner's computer.
    fn stands(&self, proposal: &Proposal) -> bool {
        let proposer = self.person_of(proposal.by);
        proposer.and_then(|p| self.role(p)) == Some(Role::Owner)
    }

    fn may_approve(&self, person: Id, proposal: &Proposal) -> bool {
        self.person_of(proposal.by) != Some(person) && !self.is_about(proposal, person)
    }

    /// Whether `person` is the subject of any change of the proposal.
    fn is_about(&self, proposal: &Proposal, person: Id) -> bool {
        proposal.ops.iter().any(|op| match op {
            Proposable::AddDevice { person: of, .. } | Proposable::SetRole { person: of, .. } => {
                *of == person
            }
            Proposable::RemoveDevice { device } => self.person_of(*device) == Some(person),
            Proposable::ReplaceRecovery { .. } => false,
        })
    }

    /// Whose computer `device` is.
    fn person_of(&self, device: Id) -> Option<Id> {
        self.computer(device).map(|c| c.person)
    }
}
