//! Who may change the computers and people of a team, and what each change leaves behind.

use brain_seal::{Held, MOST_DEVICES, Refused, Role, Team, TeamOp};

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

/// Computer 4 with any one of `old`'s id and keys is not added.
fn one_field_of_is_refused(log: &mut TeamLog, old: &Pc) {
    for copy in 0..4 {
        let mut new = pc(4).device;
        let old = old.device.clone();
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
}

#[test]
fn a_key_or_an_id_listed_once_is_never_listed_again() {
    let mut log = TeamLog::new();
    one_field_of_is_refused(&mut log, &pc(1));
    assert_eq!(log.send(&pc(1), change(kit(&pc(1))), 1), refused("listed"));
    log.ok(&pc(1), change(kit(&pc(98))), 1);
    assert_eq!(log.send(&pc(1), change(kit(&pc(99))), 1), refused("listed"));
    // Nor any one field of the replaced kit.
    one_field_of_is_refused(&mut log, &pc(99));
}

#[test]
fn two_people_with_a_computer_never_have_one_name() {
    let named = |person, name: &str, pc: &Pc| {
        change(brain_seal::Proposable::AddDevice {
            person,
            name: name.into(),
            device: pc.device.clone(),
        })
    };
    let mut log = TeamLog::new();
    assert_eq!(
        log.send(&pc(1), named(CY, "Ada", &pc(3)), 1),
        refused("name")
    );
    log.ok(&pc(1), named(CY, "Cy", &pc(3)), 1);
    // Nor one that only its capitals tell apart.
    assert_eq!(
        log.send(&pc(1), named(BO, "cY", &pc(4)), 1),
        refused("name")
    );
    assert_eq!(
        log.send(&pc(1), named(BO, "Cy", &pc(4)), 1),
        refused("name")
    );
    // Cy's own second computer is no second Cy.
    log.ok(&pc(1), named(CY, "Cy", &pc(4)), 1);

    // With no computer left the name is free, and then it is the other's.
    log.ok(&pc(1), change(remove(&pc(3))), 0);
    log.ok(&pc(1), change(remove(&pc(4))), 0);
    log.ok(&pc(1), named(BO, "Cy", &pc(5)), 1);
    assert_eq!(
        log.send(&pc(1), named(CY, "Cy", &pc(6)), 1),
        refused("name")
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

#[test]
fn with_two_owners_some_changes_are_not_written_alone() {
    let mut log = TeamLog::two_owners();
    let waiting = [
        (change(add(CY, &pc(4))), 1),
        (change(kit(&pc(98))), 1),
        (change(role(CY, Role::Owner)), 0),
        // Setting the role of owner waits even where it changes nothing.
        (change(role(BO, Role::Owner)), 0),
        (change(role(ADA, Role::Owner)), 0),
        (change(role(BO, Role::Member)), 0),
        (change(role(ADA, Role::Member)), 0),
        (change(remove(&pc(2))), 0),
    ];
    for (op, wraps) in waiting {
        assert_eq!(log.send(&pc(1), op, wraps), refused("second yes"));
    }
    // A member's computer and your own need no second yes, and neither does the kit.
    log.ok(&pc(1), change(remove(&pc(3))), 0);
    log.ok(&pc(99), change(add(ADA, &pc(5))), 1);
    assert!(log.team.computers().iter().all(|c| c.confirmed));
    log.ok(&pc(1), change(remove(&pc(5))), 0);
    log.ok(&pc(99), change(kit(&pc(98))), 1);
}

/// For a change of who is an owner and for a removal the role alone counts.
#[test]
fn an_owner_with_no_confirmed_computer_is_not_demoted_or_removed_from_alone() {
    let mut log = TeamLog::new();
    log.join(BO, &pc(2));
    log.ok(&pc(1), change(add(CY, &pc(3))), 1);
    log.ok(&pc(1), change(role(CY, Role::Owner)), 0);
    log.ok(&pc(1), change(role(BO, Role::Owner)), 0);
    for op in [role(CY, Role::Member), remove(&pc(3))] {
        assert_eq!(log.send(&pc(2), change(op), 0), refused("second yes"));
    }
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
    for op in [remove(&pc(2)), role(CY, Role::Owner)] {
        assert_eq!(log.send(&pc(99), change(op), 0), refused("recovery key"));
    }
}

/// So an owner who lost every computer comes back with the kit alone.
#[test]
fn the_kit_adds_to_an_owner_with_no_confirmed_computer() {
    let mut log = TeamLog::new();
    log.ok(&pc(1), change(add(CY, &pc(2))), 1);
    log.ok(&pc(1), change(role(CY, Role::Owner)), 0);
    log.ok(&pc(99), change(add(CY, &pc(4))), 1);
    let computers = log.team.computers();
    let confirmed = |n| {
        let id = pc(n).device.id;
        computers
            .iter()
            .find(|c| c.device.id == id)
            .unwrap()
            .confirmed
    };
    assert_eq!((confirmed(2), confirmed(4)), (false, true));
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

/// Or no key could be made for the others while it is listed.
#[test]
fn a_computer_or_kit_no_key_can_be_wrapped_to_is_refused() {
    for wrap in no_wrap_keys() {
        let mut bad = pc(5);
        bad.device.wrap = wrap;
        let mut log = TeamLog::new();
        for op in [add(CY, &bad), kit(&bad)] {
            assert_eq!(log.send(&pc(1), change(op), 1), refused("wrap key"));
        }
        for (first, kit) in [(&bad, &pc(99)), (&pc(1), &bad)] {
            let e = genesis(first, kit);
            let made = Team::from_genesis(&e.op, &e.position, &e.clear, e.hash, e.author);
            assert_eq!(made.map(drop), Err(Refused::Rule("wrap key")));
        }
    }
}

/// Computer 3 under an id and keys of its own for each `n`, to fill a team with.
fn many(n: usize) -> Pc {
    let mut new = pc(3);
    let tag = u16::try_from(n).unwrap().to_be_bytes();
    new.device.id[..2].copy_from_slice(&tag);
    new.device.identity.ed25519[..2].copy_from_slice(&tag);
    new.device.wrap.0[1152..1154].copy_from_slice(&tag);
    new.device.access[..2].copy_from_slice(&tag);
    new
}

#[test]
fn the_two_hundred_and_first_device_is_refused() {
    let mut log = TeamLog::new();
    for n in 1..MOST_DEVICES {
        log.ok(&pc(1), change(add(CY, &many(n + 1000))), 1);
    }
    assert_eq!(
        log.send(&pc(1), change(add(CY, &many(2000))), 1),
        refused("full")
    );
    // An owner who lost every computer is let back in by the kit, which can take none out.
    for n in 3000..3008 {
        log.ok(&pc(99), change(add(ADA, &many(n))), 1);
    }
    assert_eq!(
        log.send(&pc(99), change(add(ADA, &many(4000))), 1),
        refused("full")
    );
    for n in 1001..1009 {
        log.ok(&pc(1), change(remove(&many(n))), 0);
        assert_eq!(
            log.send(&pc(1), change(add(CY, &many(2000))), 1),
            refused("full")
        );
    }
    log.ok(&pc(1), change(remove(&many(1009))), 0);
    log.ok(&pc(1), change(add(CY, &many(2000))), 1);
}

/// The most is judged at each computer added, so one taken out first makes no room past it.
#[test]
fn past_the_most_one_computer_is_not_proposed_in_place_of_another() {
    let mut log = TeamLog::new();
    log.join(BO, &pc(2));
    for n in 2..MOST_DEVICES {
        log.ok(&pc(1), change(add(CY, &many(n + 1000))), 1);
    }
    log.ok(&pc(99), change(add(ADA, &many(3000))), 1);
    log.ok(&pc(1), change(role(BO, Role::Owner)), 0);
    let ops = vec![remove(&many(1002)), add(CY, &many(2000))];
    assert_eq!(
        log.send(&pc(1), TeamOp::Propose { ops }, 0),
        refused("full")
    );
}

/// Each proposal fits alone. Approved together, the second adds to a full team before it removes.
#[test]
fn an_approval_is_refused_where_one_of_its_adds_finds_the_team_full() {
    let mut log = TeamLog::new();
    log.join(BO, &pc(2));
    for n in 3..MOST_DEVICES {
        log.ok(&pc(1), change(add(CY, &many(n + 1000))), 1);
    }
    log.ok(&pc(1), change(role(BO, Role::Owner)), 0);
    let mut propose = |ops| log.ok(&pc(1), TeamOp::Propose { ops }, 0);
    let one = propose(vec![add(CY, &many(2000))]);
    let other = propose(vec![add(CY, &many(2001)), remove(&many(1003))]);
    let both = TeamOp::Approve {
        proposals: vec![one, other],
    };
    assert_eq!(log.send(&pc(2), both, 2), refused("full"));
    let proposals = vec![other];
    log.ok(&pc(2), TeamOp::Approve { proposals }, 1);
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
        (TeamOp::NewEpoch { epoch: 2 }, 4),
        (
            TeamOp::Propose {
                ops: vec![add(CY, &pc(5))],
            },
            0,
        ),
        (TeamOp::Withdraw { proposals: vec![] }, 0),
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
        TeamOp::Propose {
            ops: vec![add(CY, &pc(4))],
        },
        TeamOp::Approve { proposals: vec![] },
        TeamOp::Withdraw { proposals: vec![] },
        TeamOp::NewEpoch { epoch: 2 },
        TeamOp::Confirm {
            device: pc(1).device.id,
        },
    ];
    for op in ops {
        assert_eq!(log.send(&pc(3), op, 0), refused("not an owner"));
    }
}

#[test]
fn a_member_reads_the_team_log_only_and_the_kit_adds_to_either() {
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
    // No second yes is waited for that nobody could give.
    log.ok(&pc(1), change(add(CY, &pc(3))), 1);
}
