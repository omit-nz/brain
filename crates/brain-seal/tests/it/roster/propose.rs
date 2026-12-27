//! What waits for a second owner's yes: who may give it, who may drop it, and when it lapses.

use brain_seal::{Proposable, Role, TeamOp};

use super::support::*;

fn propose(ops: &[Proposable]) -> TeamOp {
    TeamOp::Propose { ops: ops.to_vec() }
}

fn approve(proposals: &[[u8; 32]]) -> TeamOp {
    TeamOp::Approve {
        proposals: proposals.to_vec(),
    }
}

fn withdraw(proposals: &[[u8; 32]]) -> TeamOp {
    TeamOp::Withdraw {
        proposals: proposals.to_vec(),
    }
}

/// `TeamLog::two_owners`, and a third owner when asked.
fn owners(third: bool) -> TeamLog {
    let mut log = TeamLog::two_owners();
    if third {
        let cy = log.ok(&pc(1), propose(&[role(CY, Role::Owner)]), 0);
        log.ok(&pc(2), approve(&[cy]), 0);
    }
    log
}

fn has(log: &TeamLog, n: u8) -> bool {
    let id = pc(n).device.id;
    log.team.computers().iter().any(|c| c.device.id == id)
}

#[test]
fn one_owner_alone_needs_no_second_yes() {
    let mut log = TeamLog::new();
    log.join(CY, &pc(3));
    log.ok(&pc(1), change(add(ADA, &pc(4))), 1);
    log.ok(&pc(1), change(kit(&pc(98))), 1);
    log.ok(&pc(1), change(role(CY, Role::Owner)), 0);
}

#[test]
fn two_owners_need_one_and_a_members_removal_does_not() {
    let mut log = owners(false);
    log.ok(&pc(1), change(remove(&pc(3))), 0);
    let ops = [add(CY, &pc(4))];
    let asked = log.ok(&pc(1), propose(&ops), 0);
    assert!(!has(&log, 4));
    let pending = log.team.pending();
    assert_eq!(
        (pending[0].hash, pending[0].by, &pending[0].ops[..]),
        (asked, pc(1).device.id, &ops[..])
    );
    assert_eq!(log.send(&pc(2), approve(&[asked]), 0), refused("wraps"));
    log.ok(&pc(2), approve(&[asked]), 1);
    assert!(has(&log, 4) && log.team.pending().is_empty());
    let added = log.team.computers();
    assert!(
        !added
            .iter()
            .any(|c| c.device.id == pc(4).device.id && c.confirmed)
    );
    assert_eq!(log.send(&pc(2), approve(&[asked]), 1), refused("proposal"));
}

#[test]
fn neither_the_proposer_nor_a_subject_approves() {
    let mut log = owners(true);
    let asked = log.ok(&pc(1), propose(&[role(BO, Role::Member)]), 0);
    for by in [1, 2] {
        assert_eq!(log.send(&pc(by), approve(&[asked]), 0), refused("approver"));
    }
    assert_eq!(log.send(&pc(99), approve(&[asked]), 0), refused("approver"));
    log.ok(&pc(3), approve(&[asked]), 0);
    let bo = log.team.people().into_iter().find(|p| p.id == BO).unwrap();
    assert_eq!(bo.role, Role::Member);
    let listed = log.team.access_list();
    let right = listed.iter().find(|l| l.key == pc(2).device.access);
    assert_eq!(right.unwrap().right, brain_seal::Held::Read);
}

#[test]
fn an_unconfirmed_computer_approves_nothing() {
    let mut log = owners(false);
    let asked = log.ok(&pc(1), propose(&[add(BO, &pc(4))]), 0);
    log.ok(&pc(99), approve(&[asked]), 1);
    let asked = log.ok(&pc(1), propose(&[add(CY, &pc(5))]), 0);
    assert_eq!(
        log.send(&pc(4), approve(&[asked]), 1),
        refused("unconfirmed")
    );
    log.ok(&pc(2), approve(&[asked]), 1);
}

#[test]
fn an_approval_wraps_to_a_computer_it_also_removes() {
    let mut log = owners(false);
    let passing = propose(&[add(CY, &pc(4)), remove(&pc(4))]);
    let asked = log.ok(&pc(1), passing, 0);
    assert_eq!(log.send(&pc(2), approve(&[asked]), 0), refused("wraps"));
    log.ok(&pc(2), approve(&[asked]), 1);
    assert!(!has(&log, 4));
}

#[test]
fn the_kit_approves_only_where_no_other_owner_can() {
    let mut log = owners(false);
    let asked = log.ok(&pc(1), propose(&[add(CY, &pc(4))]), 0);
    assert_eq!(log.send(&pc(99), approve(&[asked]), 1), refused("approver"));
    let both = log.ok(&pc(1), propose(&[add(BO, &pc(5))]), 0);
    log.ok(&pc(99), approve(&[both]), 1);
    let pending: Vec<_> = log.team.pending().iter().map(|p| p.hash).collect();
    assert_eq!(pending, [asked]);
}

#[test]
fn the_kit_approves_a_removal_and_a_new_kit_together_with_two_owners() {
    let mut log = owners(false);
    let ops = [remove(&pc(2)), kit(&pc(98))];
    let asked = log.ok(&pc(1), propose(&ops), 0);
    assert!(has(&log, 2));
    log.ok(&pc(99), approve(&[asked]), 1);
    assert!(!has(&log, 2));
    assert_eq!(log.team.kit(), &pc(98).device);
}

#[test]
fn the_creator_approves_a_second_owners_change() {
    let mut log = owners(false);
    let asked = log.ok(&pc(2), propose(&[add(CY, &pc(4))]), 0);
    log.ok(&pc(1), approve(&[asked]), 1);
    assert!(has(&log, 4));
}

#[test]
fn a_proposal_is_approved_or_withdrawn_whole_and_checked_whole() {
    let mut log = owners(false);
    let bad = [add(CY, &pc(4)), remove(&pc(44))];
    assert_eq!(
        log.send(&pc(1), propose(&bad), 0),
        refused("unknown computer")
    );
    assert_eq!(log.send(&pc(1), propose(&[]), 0), refused("proposal"));
    assert!(log.team.pending().is_empty());
    let asked = log.ok(&pc(1), propose(&[add(CY, &pc(4))]), 0);
    for proposals in [&[][..], &[asked, asked], &[[9; 32]]] {
        assert_eq!(log.send(&pc(2), approve(proposals), 1), refused("proposal"));
        assert_eq!(
            log.send(&pc(2), withdraw(proposals), 0),
            refused("proposal")
        );
    }
    assert_eq!(
        log.send(&pc(99), propose(&[add(ADA, &pc(5))]), 0),
        refused("recovery key")
    );
    assert_eq!(
        log.send(&pc(99), withdraw(&[asked]), 0),
        refused("recovery key")
    );
}

#[test]
fn proposals_approved_together_are_made_all_or_none() {
    let mut log = owners(false);
    let mut ask = |op| log.ok(&pc(1), propose(&[op]), 0);
    let four = ask(add(CY, &pc(4)));
    let five = ask(add(CY, &pc(5)));
    let four_again = ask(add(CY, &pc(4)));
    let clash = [four, five, four_again];
    assert_eq!(log.send(&pc(2), approve(&clash), 3), refused("listed"));
    assert!(!has(&log, 4) && !has(&log, 5));
    assert_eq!(log.team.pending().len(), 3);
    let both = [four, five];
    assert_eq!(log.send(&pc(2), approve(&both), 1), refused("wraps"));
    log.ok(&pc(2), approve(&both), 2);
    assert!(has(&log, 4) && has(&log, 5));
    assert!(log.team.pending().is_empty(), "the third lapsed");
}

/// As it is where the two are approved in two entries.
#[test]
fn a_proposal_is_not_made_after_one_that_took_its_proposers_authority() {
    for loses in [role(BO, Role::Member), remove(&pc(2))] {
        let mut log = owners(true);
        let first = log.ok(&pc(1), propose(&[loses]), 0);
        let theirs = log.ok(&pc(2), propose(&[add(ADA, &pc(4))]), 0);
        let before = log.team.pending();
        assert_eq!(
            log.send(&pc(3), approve(&[first, theirs]), 1),
            refused("proposal")
        );
        assert!(!has(&log, 4) && has(&log, 2));
        assert_eq!(log.team.pending(), before);
        // Bo still had the right when theirs was made.
        log.ok(&pc(3), approve(&[theirs, first]), 1);
        assert!(has(&log, 4));
    }
}

/// The first makes an owner who could say yes to the second, as it would in an entry before it.
#[test]
fn the_kit_approves_no_proposal_after_one_that_made_an_owner_who_could() {
    let mut log = owners(false);
    let first = [add(BO, &pc(4)), role(CY, Role::Owner)];
    let first = log.ok(&pc(1), propose(&first), 0);
    let second = log.ok(&pc(1), propose(&[remove(&pc(2))]), 0);
    assert_eq!(
        log.send(&pc(99), approve(&[first, second]), 1),
        refused("approver")
    );
    assert!(has(&log, 2) && !has(&log, 4));
    log.ok(&pc(99), approve(&[second, first]), 1);
    assert!(!has(&log, 2) && has(&log, 4));
}

/// Each is judged as if it had an entry of its own, down to who signed that and who sent it.
#[test]
fn nothing_is_approved_after_a_proposal_that_took_the_kit_or_the_sender_away() {
    for (gone, rule) in [(kit(&pc(98)), "unlisted"), (remove(&pc(5)), "author")] {
        let mut log = owners(false);
        let another = log.ok(&pc(2), propose(&[add(ADA, &pc(5))]), 0);
        log.ok(&pc(99), approve(&[another]), 1);
        let device = pc(5).device.id;
        log.ok(&pc(1), TeamOp::Confirm { device }, 0);
        let first = log.ok(&pc(1), propose(&[remove(&pc(2)), gone.clone()]), 0);
        let second = log.ok(&pc(1), propose(&[add(CY, &pc(4))]), 0);
        let wraps = 1 + usize::from(gone == kit(&pc(98)));
        let before = log.team.pending();
        let mut both = log.entry(&pc(99), approve(&[first, second]), clear(wraps, None));
        both.author = pc(5).device.access;
        assert_eq!(log.apply(&both), refused(rule));
        assert!(has(&log, 2) && has(&log, 5) && !has(&log, 4));
        assert_eq!(log.team.pending(), before);
    }
}

#[test]
fn an_owners_other_computer_does_not_approve_what_they_asked() {
    let mut log = owners(false);
    let another = log.ok(&pc(2), propose(&[add(ADA, &pc(5))]), 0);
    log.ok(&pc(99), approve(&[another]), 1);
    let device = pc(5).device.id;
    log.ok(&pc(1), TeamOp::Confirm { device }, 0);
    let asked = log.ok(&pc(1), propose(&[add(CY, &pc(4))]), 0);
    assert_eq!(log.send(&pc(5), approve(&[asked]), 1), refused("approver"));
    log.ok(&pc(2), approve(&[asked]), 1);
}

/// The kit stands in for an owner who could say yes, and one with no confirmed computer cannot.
#[test]
fn the_kit_approves_where_the_only_other_owner_has_no_confirmed_computer() {
    let mut log = TeamLog::new();
    log.join(BO, &pc(2));
    log.ok(&pc(1), change(add(CY, &pc(3))), 1);
    log.ok(&pc(1), change(role(CY, Role::Owner)), 0);
    log.ok(&pc(1), change(role(BO, Role::Owner)), 0);
    let asked = log.ok(&pc(1), propose(&[add(BO, &pc(4))]), 0);
    log.ok(&pc(99), approve(&[asked]), 1);
}

#[test]
fn a_proposal_is_dropped_only_when_an_op_can_no_longer_apply() {
    let mut log = owners(false);
    let asked = log.ok(&pc(1), propose(&[add(CY, &pc(4))]), 0);
    log.ok(&pc(1), change(remove(&pc(3))), 0);
    assert_eq!(log.team.pending().len(), 1);
    log.ok(&pc(99), change(add(ADA, &pc(4))), 1);
    assert!(log.team.pending().is_empty());
    assert_eq!(log.send(&pc(2), approve(&[asked]), 1), refused("proposal"));
}

#[test]
fn the_subject_cannot_drop_it_by_rotating() {
    let mut log = owners(false);
    log.ok(&pc(1), propose(&[remove(&pc(2))]), 0);
    log.ok(&pc(2), TeamOp::NewEpoch { epoch: 2 }, 4);
    assert_eq!(log.team.pending().len(), 1);
}

#[test]
fn the_subject_cannot_withdraw_a_new_kit_that_travels_with_their_removal() {
    let mut log = owners(false);
    let ops = [remove(&pc(2)), kit(&pc(98))];
    let asked = log.ok(&pc(1), propose(&ops), 0);
    assert_eq!(
        log.send(&pc(2), withdraw(&[asked]), 0),
        refused("withdrawer")
    );
    log.ok(&pc(1), withdraw(&[asked]), 0);
    assert!(log.team.pending().is_empty());
}

#[test]
fn an_owner_who_is_not_a_subject_withdraws_and_the_proposer_drops_its_own() {
    let mut log = owners(false);
    let asked = log.ok(&pc(1), propose(&[add(CY, &pc(4))]), 0);
    let own = log.ok(&pc(2), propose(&[add(BO, &pc(5))]), 0);
    log.ok(&pc(2), withdraw(&[asked]), 0);
    let pending: Vec<_> = log.team.pending().iter().map(|p| p.hash).collect();
    assert_eq!(pending, [own]);
    log.ok(&pc(2), withdraw(&[own]), 0);
    assert!(log.team.pending().is_empty());
}

#[test]
fn proposals_withdrawn_together_are_dropped_all_or_none() {
    let mut log = owners(false);
    let theirs = log.ok(&pc(1), propose(&[add(CY, &pc(4))]), 0);
    let about_bo = log.ok(&pc(1), propose(&[remove(&pc(2))]), 0);
    let both = withdraw(&[theirs, about_bo]);
    assert_eq!(log.send(&pc(2), both, 0), refused("withdrawer"));
    assert_eq!(log.team.pending().len(), 2);
    log.ok(&pc(1), withdraw(&[theirs, about_bo]), 0);
    assert!(log.team.pending().is_empty());
}

#[test]
fn an_adder_removes_only_an_unconfirmed_computer_alone() {
    let mut log = owners(false);
    let asked = log.ok(&pc(1), propose(&[add(BO, &pc(4))]), 0);
    log.ok(&pc(99), approve(&[asked]), 1);
    log.ok(&pc(1), change(remove(&pc(4))), 0);

    // Another owner did not add it.
    let mut log = owners(true);
    let asked = log.ok(&pc(1), propose(&[add(BO, &pc(4))]), 0);
    log.ok(&pc(3), approve(&[asked]), 1);
    assert_eq!(
        log.send(&pc(3), change(remove(&pc(4))), 0),
        refused("second yes")
    );

    let mut log = owners(false);
    let asked = log.ok(&pc(1), propose(&[add(BO, &pc(4))]), 0);
    log.ok(&pc(99), approve(&[asked]), 1);
    log.ok(
        &pc(1),
        TeamOp::Confirm {
            device: pc(4).device.id,
        },
        0,
    );
    assert_eq!(
        log.send(&pc(1), change(remove(&pc(4))), 0),
        refused("second yes")
    );
}

#[test]
fn another_owner_confirms_a_computer_its_adder_left() {
    let mut log = owners(false);
    let asked = log.ok(&pc(1), propose(&[add(ADA, &pc(4))]), 0);
    log.ok(&pc(2), approve(&[asked]), 1);
    log.ok(
        &pc(2),
        TeamOp::Confirm {
            device: pc(4).device.id,
        },
        0,
    );
}

#[test]
fn a_demoted_owners_earlier_change_of_role_is_not_taken_again() {
    let mut log = owners(false);
    let before = log.entry(&pc(2), propose(&[role(CY, Role::Owner)]), clear(0, None));
    log.apply(&before).unwrap();
    let asked = log.ok(&pc(1), propose(&[role(BO, Role::Member)]), 0);
    log.ok(&pc(99), approve(&[asked]), 0);
    assert_eq!(log.apply(&before), refused("position"));
    assert_eq!(
        log.send(&pc(2), change(role(CY, Role::Owner)), 0),
        refused("not an owner")
    );
}

#[test]
fn a_proposal_goes_with_its_proposers_authority() {
    // Demoted.
    let mut log = owners(true);
    log.ok(&pc(2), propose(&[add(BO, &pc(4))]), 0);
    let demote = log.ok(&pc(1), propose(&[role(BO, Role::Member)]), 0);
    log.ok(&pc(3), approve(&[demote]), 0);
    assert!(log.team.pending().is_empty());
    // Removed.
    let mut log = owners(true);
    let asked = log.ok(&pc(2), propose(&[add(BO, &pc(4))]), 0);
    let gone = log.ok(&pc(1), propose(&[remove(&pc(2))]), 0);
    log.ok(&pc(3), approve(&[gone]), 0);
    assert!(log.team.pending().is_empty());
    assert_eq!(log.send(&pc(1), approve(&[asked]), 1), refused("proposal"));
}

/// A proposer cannot shed its own name from a proposal and then approve it from another computer.
#[test]
fn a_proposal_of_a_computer_since_removed_by_itself_is_gone() {
    let mut log = owners(false);
    let asked = log.ok(&pc(1), propose(&[add(ADA, &pc(4))]), 0);
    log.ok(&pc(99), change(add(ADA, &pc(5))), 1);
    log.ok(&pc(1), change(remove(&pc(1))), 0);
    assert_eq!(log.send(&pc(5), approve(&[asked]), 1), refused("proposal"));
}

#[test]
fn proposals_are_few_and_small() {
    let mut log = owners(false);
    let one = remove(&pc(3));
    let many = vec![role(CY, Role::Owner); 33];
    assert_eq!(log.send(&pc(1), propose(&many), 0), refused("proposal"));
    log.ok(&pc(1), propose(&many[..32]), 0);
    for _ in 1..8 {
        log.ok(&pc(1), propose(std::slice::from_ref(&one)), 0);
    }
    assert_eq!(
        log.send(&pc(1), propose(std::slice::from_ref(&one)), 0),
        refused("proposal")
    );
    log.ok(&pc(2), propose(std::slice::from_ref(&one)), 0);
    // The bound is a computer's, not its person's.
    log.ok(&pc(99), change(add(ADA, &pc(4))), 1);
    log.ok(&pc(4), propose(&[one]), 0);
}

#[test]
fn a_proposal_about_its_proposer_is_withdrawn_from_their_other_computer() {
    let mut log = owners(false);
    log.ok(&pc(99), change(add(ADA, &pc(4))), 1);
    let asked = log.ok(&pc(1), propose(&[add(ADA, &pc(5))]), 0);
    log.ok(&pc(4), withdraw(&[asked]), 0);
    assert!(log.team.pending().is_empty());
}
