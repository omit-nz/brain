//! Who may change the computers and people of a team, and what each change leaves behind.

use brain_seal::{Held, MOST_DEVICES, Refused, Role, TeamOp};

use super::support::*;

#[test]
fn an_operation_the_roster_does_not_authorise_is_refused() {
    let mut log = TeamLog::new();
    log.join(CY, &pc(3));
    let add_four = || change(add(CY, &pc(4)));

    assert_eq!(log.send(&pc(3), add_four(), 1), refused("not an owner"));
    assert_eq!(log.send(&pc(4), add_four(), 1), refused("unlisted"));

    let kit_device = change(remove(&pc(99)));
    assert_eq!(log.send(&pc(1), kit_device, 0), refused("recovery key"));
    assert_eq!(
        log.send(&pc(3), change(kit(&pc(98))), 1),
        refused("not an owner")
    );

    log.ok(&pc(1), change(remove(&pc(3))), 0);
    assert_eq!(log.send(&pc(3), add_four(), 1), refused("unlisted"));
    assert_eq!(
        log.send(&pc(3), change(kit(&pc(98))), 1),
        refused("unlisted")
    );
    assert_eq!(
        log.send(&pc(1), change(add(CY, &pc(3))), 1),
        refused("listed")
    );
}

#[test]
fn a_key_or_an_id_listed_once_is_never_listed_again() {
    let mut log = TeamLog::new();
    for copy in 0..4 {
        let mut new = pc(4).device;
        let old = pc(1).device;
        match copy {
            0 => new.id = old.id,
            1 => new.identity = old.identity,
            2 => new.wrap = old.wrap,
            _ => new.access = old.access,
        }
        let op = change(brain_seal::Proposable::AddDevice {
            person: CY,
            name: "Cy".into(),
            device: new,
        });
        assert_eq!(log.send(&pc(1), op, 1), refused("listed"), "{copy}");
    }
    assert_eq!(
        log.send_with(&pc(1), &pc(99), change(kit(&pc(1))), 1),
        refused("listed")
    );
    log.ok_with(&pc(1), &pc(99), change(kit(&pc(98))), 1);
    assert_eq!(
        log.send_with(&pc(1), &pc(98), change(kit(&pc(99))), 1),
        refused("listed")
    );
}

#[test]
fn a_removed_computer_stays_listed_as_removed() {
    let mut log = TeamLog::new();
    log.join(CY, &pc(3));
    log.ok(&pc(1), change(remove(&pc(3))), 0);
    let removed = log.team.removed();
    assert_eq!(
        (removed[0].person, removed[0].device, removed[0].until_seq),
        (CY, pc(3).device.id, log.seq)
    );
    let listed = log.team.access_list();
    let of_three = listed.iter().find(|l| l.key == pc(3).device.access);
    assert_eq!(
        of_three.unwrap().right,
        Held::Removed { until_seq: log.seq }
    );
    assert_eq!(
        log.send(&pc(1), change(remove(&pc(3))), 0),
        refused("unknown computer")
    );
}

#[test]
fn a_computer_is_confirmed_by_another_confirmed_owner_computer() {
    let mut log = TeamLog::new();
    log.join(CY, &pc(3));
    log.ok(&pc(1), change(add(ADA, &pc(4))), 1);
    log.ok(&pc(1), change(add(ADA, &pc(5))), 1);
    let confirm = |of: u8| TeamOp::Confirm {
        device: pc(of).device.id,
    };
    assert_eq!(log.send(&pc(4), confirm(4), 0), refused("unconfirmed"));
    assert_eq!(log.send(&pc(4), confirm(5), 0), refused("unconfirmed"));
    assert_eq!(log.send(&pc(1), confirm(1), 0), refused("confirm"));
    assert_eq!(log.send(&pc(3), confirm(4), 0), refused("not an owner"));
    assert_eq!(log.send(&pc(99), confirm(4), 0), refused("recovery key"));
    log.ok(&pc(1), confirm(4), 0);
    assert_eq!(log.send(&pc(1), confirm(4), 0), refused("confirm"));
    log.ok(&pc(4), confirm(5), 0);
}

/// Held to the kit whoever signs, an owner's own computer included, and to the kit held now.
fn needs_the_kit(op: &TeamOp, wraps: usize) {
    for by in [1, 2] {
        let mut log = TeamLog::two_owners();
        assert_eq!(
            log.send(&pc(by), op.clone(), wraps),
            refused("kit approval")
        );
        for other in [2, 3, 98] {
            let by_other = log.send_with(&pc(by), &pc(other), op.clone(), wraps);
            assert_eq!(by_other, refused("approver"), "{other}");
        }
        let mut twice = log.entry(&pc(by), op.clone(), clear(wraps, None));
        twice.approve(&pc(99));
        twice.approve(&pc(2));
        assert_eq!(log.apply(&twice), refused("approver"));
        log.ok_with(&pc(by), &pc(99), op.clone(), wraps);
    }
    let mut log = TeamLog::two_owners();
    assert_eq!(
        log.send(&pc(99), op.clone(), wraps),
        refused("recovery key")
    );
}

#[test]
fn an_owner_computer_is_not_removed_without_the_kit() {
    needs_the_kit(&change(remove(&pc(2))), 0);
    needs_the_kit(&change(remove(&pc(1))), 0);
}

#[test]
fn an_owner_is_not_demoted_without_the_kit() {
    needs_the_kit(&change(role(BO, Role::Member)), 0);
}

#[test]
fn the_kit_is_not_replaced_without_the_kit() {
    needs_the_kit(&change(kit(&pc(98))), 1);
}

#[test]
fn a_team_of_one_owner_is_held_to_the_same_rules() {
    let mut log = TeamLog::new();
    log.join(ADA, &pc(4));
    for (op, wraps) in [(change(kit(&pc(98))), 1), (change(remove(&pc(4))), 0)] {
        let alone = log.send(&pc(1), op.clone(), wraps);
        assert_eq!(alone, refused("kit approval"));
        let kit = if wraps == 1 { 99 } else { 98 };
        log.ok_with(&pc(1), &pc(kit), op, wraps);
    }
}

#[test]
fn a_members_removal_needs_no_kit() {
    let mut log = TeamLog::two_owners();
    let with = log.send_with(&pc(1), &pc(99), change(remove(&pc(3))), 0);
    assert_eq!(with, refused("approver"));
    log.ok(&pc(1), change(remove(&pc(3))), 0);
}

#[test]
fn one_owner_adds_an_owner_alone() {
    let mut log = TeamLog::two_owners();
    log.ok(&pc(1), change(role(CY, Role::Owner)), 0);
    log.join(ADA, &pc(4));
    let with = log.send_with(&pc(1), &pc(99), change(add(ADA, &pc(5))), 1);
    assert_eq!(with, refused("approver"));
}

#[test]
fn an_approval_fits_one_entry_only() {
    let mut log = TeamLog::two_owners();
    let mut e = log.entry(&pc(1), change(remove(&pc(2))), clear(0, None));
    e.approve(&pc(99));
    let approval = e.op.approvals[0].clone();
    // The same operation one entry later, one by another signer, and another operation.
    log.seq += 1;
    for (by, op) in [
        (1, remove(&pc(2))),
        (2, remove(&pc(2))),
        (1, remove(&pc(1))),
    ] {
        let mut other = log.entry(&pc(by), change(op), clear(0, None));
        other.op.approvals.push(approval.clone());
        assert_eq!(log.apply(&other), refused("signature"));
    }
    // An operation's own signature is not an approval of it.
    let mut own = log.entry(&pc(99), change(remove(&pc(2))), clear(0, None));
    let signature = own.op.signature.clone();
    own = log.entry(&pc(1), change(remove(&pc(2))), clear(0, None));
    own.op.approvals.push(brain_seal::Approval {
        by: pc(99).device.id,
        signature,
    });
    assert_eq!(log.apply(&own), refused("signature"));
}

#[test]
fn a_demoted_owners_earlier_change_of_role_is_not_taken_again() {
    let mut log = TeamLog::two_owners();
    let promoted = log.entry(&pc(2), change(role(CY, Role::Owner)), clear(0, None));
    log.apply(&promoted).unwrap();
    log.ok_with(&pc(1), &pc(99), change(role(CY, Role::Member)), 0);
    log.ok_with(&pc(1), &pc(99), change(role(BO, Role::Member)), 0);
    assert_eq!(log.apply(&promoted), refused("position"));
    let again = log.send(&pc(2), change(role(CY, Role::Owner)), 0);
    assert_eq!(again, refused("not an owner"));
}

fn void(epoch: u32, from: u64) -> TeamOp {
    TeamOp::NewEpoch {
        epoch,
        void_from: Some(from),
    }
}

/// A computer 2 that turned on the team adds a computer and moves the epoch on, and the owner
/// voids from there.
#[test]
fn a_void_leaves_the_state_before_the_entry_it_names() {
    let mut log = TeamLog::two_owners();
    let before = log.team.clone();
    let from = log.seq + 1;
    log.join(BO, &pc(6));
    log.ok(&pc(2), change(remove(&pc(3))), 0);
    let epoch = TeamOp::NewEpoch {
        epoch: 5,
        void_from: None,
    };
    log.ok(&pc(2), epoch, 4);

    let voids = |log: &TeamLog, by: u8, wraps| {
        let link = clear(wraps, Some(before.epoch()));
        let mut e = log.entry(&pc(by), void(6, from), link);
        if by != 99 {
            e.approve(&pc(99));
        }
        e
    };
    // Wrapped for the computers of the state it leads to, and signed by one of them.
    let mut by_added = log.entry(&pc(6), void(6, from), clear(4, Some(1)));
    by_added.approve(&pc(99));
    assert_eq!(log.apply(&by_added), refused("unlisted"));
    let wrong = voids(&log, 1, 5);
    assert_eq!(log.apply(&wrong), refused("wraps"));
    for by in [1, 99] {
        let mut log = TeamLog {
            team: log.team.clone(),
            seq: log.seq,
        };
        let e = voids(&log, by, 4);
        log.apply(&e).unwrap();
        assert_eq!(log.team.epoch(), 6);
        assert_eq!(log.team.computers(), before.computers());
        assert!(log.team.removed().is_empty());
        // What was voided once does not come back with a later void.
        let link = clear(4, Some(1));
        let mut e = log.entry(&pc(1), void(7, log.seq), link);
        e.approve(&pc(99));
        log.apply(&e).unwrap();
        assert_eq!(log.team.computers(), before.computers());
    }
}

#[test]
fn a_void_without_the_kit_is_refused() {
    let mut log = TeamLog::two_owners();
    let e = log.entry(&pc(1), void(2, 3), clear(3, Some(1)));
    assert_eq!(log.apply(&e), refused("kit approval"));
    for other in [2, 3, 98] {
        let mut e = log.entry(&pc(1), void(2, 3), clear(3, Some(1)));
        e.approve(&pc(other));
        assert_eq!(log.apply(&e), refused("kit approval"), "{other}");
    }
    let mut forged = log.entry(&pc(1), void(2, 3), clear(3, Some(1)));
    forged.approve(&pc(99));
    forged.op.approvals[0].signature.ed25519[0] ^= 1;
    assert_eq!(log.apply(&forged), refused("signature"));
    // Nor is one from the log's first entry, or from an entry that is not there yet.
    for from in [0, 1, 100] {
        let e = log.entry(&pc(99), void(2, from), clear(3, Some(1)));
        assert_eq!(log.apply(&e), refused("void"), "{from}");
    }
}

#[test]
fn an_unknown_rules_version_stops_the_reader() {
    let mut log = TeamLog::two_owners();
    let rules = |version| TeamOp::Rules { version };
    let newer = log.send_with(&pc(1), &pc(99), rules(2), 0);
    assert_eq!(newer, Err(Refused::Newer));
    log.ok_with(&pc(1), &pc(99), rules(1), 0);
    // What a later version may also ask for does not hide the kit's approval.
    let mut e = log.entry(&pc(1), rules(2), clear(0, None));
    e.approve(&pc(2));
    e.approve(&pc(99));
    assert_eq!(log.apply(&e), Err(Refused::Newer));
}

#[test]
fn an_unapproved_rules_entry_stops_nobody() {
    let mut log = TeamLog::two_owners();
    let rules = TeamOp::Rules { version: 2 };
    let alone = log.send(&pc(1), rules.clone(), 0);
    assert_eq!(alone, refused("kit approval"));
    let by_owner = log.send_with(&pc(1), &pc(2), rules.clone(), 0);
    assert_eq!(by_owner, refused("kit approval"));
    let mut forged = log.entry(&pc(1), rules, clear(0, None));
    forged.approve(&pc(99));
    forged.op.approvals[0].signature.ml_dsa[0] ^= 1;
    assert_eq!(log.apply(&forged), refused("kit approval"));
}

#[test]
fn the_kit_catches_up_a_team_log_before_it_adds() {
    let mut log = TeamLog::two_owners();
    let epoch = TeamOp::NewEpoch {
        epoch: 9,
        void_from: None,
    };
    log.ok(&pc(99), epoch, 4);
    log.ok(&pc(99), change(add(ADA, &pc(4))), 1);
    assert!(
        log.team
            .computers()
            .iter()
            .any(|c| c.device.id == [4; 16] && c.confirmed)
    );
}

#[test]
fn the_kit_adds_a_computer_to_an_owner_only() {
    let mut log = TeamLog::two_owners();
    for person in [CY, [0xd0; 16]] {
        assert_eq!(
            log.send(&pc(99), change(add(person, &pc(4))), 1),
            refused("recovery key")
        );
    }
    assert_eq!(
        log.send(&pc(99), change(remove(&pc(2))), 0),
        refused("recovery key")
    );
}

#[test]
fn the_last_owner_cannot_be_demoted() {
    let mut log = TeamLog::new();
    assert_eq!(
        log.send_with(&pc(1), &pc(99), change(role(ADA, Role::Member)), 0),
        refused("last owner")
    );
    assert_eq!(
        log.send(&pc(1), change(role(CY, Role::Member)), 0),
        refused("unknown person")
    );
}

#[test]
fn the_two_hundred_and_first_device_is_refused() {
    let mut log = TeamLog::new();
    let many = |n: usize| {
        let mut new = pc(3);
        let tag = u16::try_from(n).unwrap().to_be_bytes();
        new.device.id[..2].copy_from_slice(&tag);
        new.device.identity.ed25519[..2].copy_from_slice(&tag);
        new.device.wrap.0[1184..1186].copy_from_slice(&tag);
        new.device.access[..2].copy_from_slice(&tag);
        new
    };
    for n in 1..MOST_DEVICES {
        log.ok(&pc(1), change(add(CY, &many(n + 1000))), 1);
    }
    assert_eq!(
        log.send(&pc(1), change(add(CY, &many(2000))), 1),
        refused("full")
    );
    // The kit's own computer is never the one too many.
    log.ok(&pc(99), change(add(ADA, &pc(7))), 1);
    log.ok_with(&pc(1), &pc(99), change(remove(&pc(7))), 0);
    log.ok(&pc(1), change(remove(&many(1001))), 0);
    log.ok(&pc(1), change(add(CY, &many(2000))), 1);
}

/// Between being added and being confirmed a computer could be anyone's: it writes nothing.
#[test]
fn an_unconfirmed_computer_writes_nothing() {
    let mut log = TeamLog::new();
    log.join(CY, &pc(3));
    log.ok(&pc(1), change(add(ADA, &pc(4))), 1);
    let ops = [
        (change(remove(&pc(1))), 0),
        (change(remove(&pc(4))), 0),
        (change(kit(&pc(98))), 1),
        (change(add(ADA, &pc(5))), 1),
        (change(role(CY, Role::Owner)), 0),
        (
            TeamOp::NewEpoch {
                epoch: 2,
                void_from: None,
            },
            4,
        ),
    ];
    for (op, wraps) in ops {
        assert_eq!(log.send(&pc(4), op, wraps), refused("unconfirmed"));
    }
}

#[test]
fn a_member_writes_nothing() {
    let mut log = TeamLog::new();
    log.join(CY, &pc(3));
    let ops = [
        change(add(CY, &pc(4))),
        change(remove(&pc(3))),
        change(role(CY, Role::Owner)),
        change(kit(&pc(98))),
        TeamOp::NewEpoch {
            epoch: 2,
            void_from: None,
        },
        TeamOp::Confirm {
            device: pc(1).device.id,
        },
    ];
    for op in ops {
        assert_eq!(log.send(&pc(3), op, 0), refused("not an owner"));
    }
}

#[test]
fn a_member_and_a_demoted_owner_read_the_team_log_only() {
    let mut log = TeamLog::two_owners();
    let right = |log: &TeamLog, n: u8| {
        let listed = log.team.access_list();
        let found = listed.iter().find(|l| l.key == pc(n).device.access);
        found.unwrap().right
    };
    assert_eq!((right(&log, 2), right(&log, 3)), (Held::Admin, Held::Read));
    log.ok(&pc(99), change(add(BO, &pc(5))), 1);
    assert_eq!(right(&log, 5), Held::Admin);
    log.ok_with(&pc(1), &pc(99), change(role(BO, Role::Member)), 0);
    assert_eq!((right(&log, 2), right(&log, 5)), (Held::Read, Held::Read));
}

#[test]
fn a_computer_sharing_the_kits_id_or_a_key_is_not_listed() {
    let mut log = TeamLog::new();
    for copy in 0..4 {
        let mut new = pc(4).device;
        let kit = pc(99).device;
        match copy {
            0 => new.id = kit.id,
            1 => new.identity = kit.identity,
            2 => new.wrap = kit.wrap,
            _ => new.access = kit.access,
        }
        let op = change(brain_seal::Proposable::AddDevice {
            person: CY,
            name: "Cy".into(),
            device: new,
        });
        assert_eq!(log.send(&pc(1), op, 1), refused("listed"), "{copy}");
    }
}

#[test]
fn a_replaced_kit_signs_nothing() {
    let mut log = TeamLog::new();
    log.ok_with(&pc(1), &pc(99), change(kit(&pc(98))), 1);
    assert_eq!(
        log.send(&pc(99), change(add(ADA, &pc(4))), 1),
        refused("unlisted")
    );
    assert_eq!(
        log.send_with(&pc(1), &pc(99), change(kit(&pc(97))), 1),
        refused("approver")
    );
}

#[test]
fn the_last_owners_last_computer_is_not_removed() {
    let mut log = TeamLog::new();
    log.join(CY, &pc(3));
    assert_eq!(
        log.send_with(&pc(1), &pc(99), change(remove(&pc(1))), 0),
        refused("last owner")
    );
}

/// An owner with no computer left counts for nothing: the other one is the last.
#[test]
fn an_owner_without_a_computer_is_not_counted() {
    let mut log = TeamLog::two_owners();
    log.ok_with(&pc(2), &pc(99), change(remove(&pc(2))), 0);
    assert_eq!(
        log.send_with(&pc(1), &pc(99), change(remove(&pc(1))), 0),
        refused("last owner")
    );
}

#[test]
fn a_wrong_number_of_wraps_is_refused_whatever_the_change() {
    let mut log = TeamLog::new();
    log.join(CY, &pc(3));
    log.ok(&pc(1), change(add(ADA, &pc(4))), 1);
    let confirm = TeamOp::Confirm {
        device: pc(4).device.id,
    };
    let ops = [
        (change(add(CY, &pc(5))), 0),
        (change(add(CY, &pc(5))), 2),
        (change(remove(&pc(3))), 1),
        (confirm, 1),
    ];
    for (op, wraps) in ops {
        assert_eq!(log.send(&pc(1), op, wraps), refused("wraps"));
    }
    let kit = log.send_with(&pc(1), &pc(99), change(kit(&pc(98))), 0);
    assert_eq!(kit, refused("wraps"));
}

/// With Admin on the relay an unvouched computer could rewrite who reads the team log.
#[test]
fn an_unconfirmed_owner_computer_reads_and_no_more() {
    let mut log = TeamLog::new();
    log.ok(&pc(1), change(add(ADA, &pc(4))), 1);
    let right = |log: &TeamLog| {
        let listed = log.team.access_list();
        let found = listed.iter().find(|l| l.key == pc(4).device.access);
        found.unwrap().right
    };
    assert_eq!(right(&log), Held::Read);
    let confirm = TeamOp::Confirm {
        device: pc(4).device.id,
    };
    log.ok(&pc(1), confirm, 0);
    assert_eq!(right(&log), Held::Admin);
}

/// An owner nobody has confirmed a computer of cannot act, so is not counted as one.
#[test]
fn an_owner_with_an_unconfirmed_computer_only_is_not_counted() {
    let mut log = TeamLog::new();
    log.ok(&pc(1), change(add(BO, &pc(2))), 1);
    log.ok(&pc(1), change(role(BO, Role::Owner)), 0);
    assert_eq!(
        log.send_with(&pc(1), &pc(99), change(remove(&pc(1))), 0),
        refused("last owner")
    );
    assert_eq!(
        log.send_with(&pc(1), &pc(99), change(role(ADA, Role::Member)), 0),
        refused("last owner")
    );
}

/// An adder takes its computer back until it is confirmed, and an owner's needs the kit after.
#[test]
fn an_adder_removes_only_an_unconfirmed_computer_alone() {
    let mut log = TeamLog::two_owners();
    log.ok(&pc(1), change(add(BO, &pc(4))), 1);
    log.ok(&pc(1), change(remove(&pc(4))), 0);
    log.ok(&pc(1), change(add(BO, &pc(5))), 1);
    log.ok(
        &pc(1),
        TeamOp::Confirm {
            device: pc(5).device.id,
        },
        0,
    );
    let alone = log.send(&pc(1), change(remove(&pc(5))), 0);
    assert_eq!(alone, refused("kit approval"));
}

#[test]
fn another_owner_confirms_a_computer_its_adder_left() {
    let mut log = TeamLog::two_owners();
    log.ok(&pc(1), change(add(ADA, &pc(4))), 1);
    log.ok(
        &pc(2),
        TeamOp::Confirm {
            device: pc(4).device.id,
        },
        0,
    );
}

/// A computer nobody can wrap to would stop every rotation after it.
#[test]
fn a_wrap_key_nobody_can_wrap_to_is_refused() {
    // Neither half may be one that `wrap` refuses.
    for half in [0..1184, 1184..1216] {
        let bad = |n| {
            let mut bad = pc(n);
            let junk = if half.start == 0 { 0xff } else { 0 };
            bad.device.wrap.0[half.clone()].fill(junk);
            bad
        };
        let mut log = TeamLog::new();
        let added = log.send(&pc(1), change(add(CY, &bad(4))), 1);
        assert_eq!(added, refused("wrap key"));
        let replaced = log.send_with(&pc(1), &pc(99), change(kit(&bad(4))), 1);
        assert_eq!(replaced, refused("wrap key"));
        for (first, recovery) in [(pc(1), bad(4)), (bad(1), pc(99))] {
            let e = genesis(&first, &recovery);
            let made = brain_seal::Team::from_genesis(&e.op, &e.position, &e.clear, e.hash);
            assert_eq!(made.map(drop), refused("wrap key").map(drop));
        }
    }
}
