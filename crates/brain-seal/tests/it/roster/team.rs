//! Who may change the computers and people of a team, and what each change leaves behind.

use brain_seal::{Held, MOST_DEVICES, Role, TeamOp};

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
    assert_eq!(log.send(&pc(1), change(kit(&pc(1))), 1), refused("listed"));
    log.ok(&pc(1), change(kit(&pc(98))), 1);
    assert_eq!(log.send(&pc(1), change(kit(&pc(99))), 1), refused("listed"));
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

#[test]
fn with_two_owners_some_changes_are_not_written_alone() {
    let mut log = TeamLog::two_owners();
    let alone = [
        (change(kit(&pc(98))), 1),
        (change(role(BO, Role::Member)), 0),
        (change(role(ADA, Role::Member)), 0),
        (change(remove(&pc(2))), 0),
    ];
    for (op, wraps) in alone {
        assert_eq!(log.send(&pc(1), op, wraps), refused("kit approval"));
    }
    // Who is added or promoted, a member's computer and your own need no other owner.
    log.ok(&pc(1), change(remove(&pc(3))), 0);
    log.ok(&pc(1), change(add(CY, &pc(4))), 1);
    log.ok(&pc(1), change(remove(&pc(4))), 0);
    log.ok(&pc(99), change(add(ADA, &pc(5))), 1);
    assert!(log.team.computers().iter().all(|c| c.confirmed));
    log.ok(&pc(1), change(remove(&pc(5))), 0);
    log.ok(&pc(99), change(kit(&pc(98))), 1);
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
        log.send(&pc(1), change(role(ADA, Role::Member)), 0),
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
        new.device.wrap.0[..2].copy_from_slice(&tag);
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
    log.ok(&pc(99), change(add(ADA, &pc(4))), 1);
    log.ok(&pc(99), change(add(BO, &pc(5))), 1);
    assert_eq!(right(&log, 5), Held::Admin);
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
    log.ok(&pc(1), change(kit(&pc(98))), 1);
    assert_eq!(
        log.send(&pc(99), change(add(ADA, &pc(4))), 1),
        refused("unlisted")
    );
}

#[test]
fn the_last_owners_last_computer_is_not_removed() {
    let mut log = TeamLog::new();
    log.join(CY, &pc(3));
    assert_eq!(
        log.send(&pc(1), change(remove(&pc(1))), 0),
        refused("last owner")
    );
}

/// An owner with no computer left counts for nothing: the other one writes alone again.
#[test]
fn an_owner_without_a_computer_is_not_counted() {
    let mut log = TeamLog::two_owners();
    log.ok(&pc(2), change(remove(&pc(2))), 0);
    log.ok(&pc(1), change(add(CY, &pc(4))), 1);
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
        (change(kit(&pc(98))), 0),
        (change(remove(&pc(3))), 1),
        (confirm, 1),
    ];
    for (op, wraps) in ops {
        assert_eq!(log.send(&pc(1), op, wraps), refused("wraps"));
    }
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
        log.send(&pc(1), change(remove(&pc(1))), 0),
        refused("last owner")
    );
    assert_eq!(
        log.send(&pc(1), change(role(ADA, Role::Member)), 0),
        refused("last owner")
    );
}

/// Until the rules that judge them are here, an approval, a void and a `Rules` count for nothing.
#[test]
fn an_approved_entry_a_voiding_epoch_and_a_rules_entry_are_refused() {
    let mut log = TeamLog::new();
    let mut e = log.entry(&pc(1), change(kit(&pc(98))), clear(1, None));
    e.op.approve(pc(99).device.id, &pc(99).key, &e.position, &e.clear);
    assert_eq!(log.apply(&e), refused("approver"));
    let void = TeamOp::NewEpoch {
        epoch: 2,
        void_from: Some(2),
    };
    assert_eq!(log.send(&pc(1), void, 2), refused("void"));
    let rules = TeamOp::Rules { version: 1 };
    assert_eq!(log.send(&pc(1), rules, 0), refused("rules"));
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
