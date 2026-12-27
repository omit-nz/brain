//! A team log's first entry, where every later entry has to sit, and its epochs.

use brain_seal::{
    BackCtx, Clear, EpochKey, FolderOp, Held, Op, Proposable, Refused, Role, SignedOp, Team,
    TeamOp, WrapCtx, WrapKind, open_back_link, unwrap,
};

use super::support::*;

fn rotate(epoch: u32) -> TeamOp {
    TeamOp::NewEpoch { epoch }
}

fn add_cy() -> TeamOp {
    TeamOp::Change(Proposable::AddDevice {
        person: CY,
        name: "Cy".into(),
        device: pc(3).device,
    })
}

#[test]
fn a_genesis_makes_a_team_of_one_owner_and_a_kit() {
    let log = TeamLog::new();
    let team = &log.team;
    assert_eq!((team.org(), team.epoch()), (ORG, 1));
    assert_eq!(team.people()[0].role, Role::Owner);
    assert!(team.computers()[0].confirmed);
    assert_eq!(team.kit(), &pc(99).device);
    let rights: Vec<_> = team
        .access_list()
        .iter()
        .map(|l| (l.key, l.right))
        .collect();
    assert_eq!(
        rights,
        [
            (pc(1).device.access, Held::Admin),
            (pc(99).device.access, Held::Recover)
        ]
    );
}

#[test]
fn a_genesis_that_is_not_the_start_of_a_team_is_refused() {
    let take = |e: Entry| {
        Team::from_genesis(&e.op, &e.position, &e.clear, e.hash, e.author)
            .map(drop)
            .unwrap_err()
    };
    // Nor do the first computer and the kit share an id or any one key.
    for copy in 0..4 {
        let (mut kit, first) = (pc(99), pc(1).device);
        match copy {
            0 => kit.device.id = first.id,
            1 => kit.device.identity = first.identity,
            2 => kit.device.wrap = first.wrap,
            _ => kit.device.access = first.access,
        }
        let shared = take(genesis(&pc(1), &kit));
        assert_eq!(shared, Refused::Rule("listed"), "{copy}");
    }
    let good = genesis(&pc(1), &pc(99));
    let at = |log, epoch, by: u8, wraps| {
        let op = good.op.op.clone();
        entry(log, 1, epoch, &pc(by), op, clear(wraps, None))
    };
    assert_eq!(take(at(ORG, 1, 1, 1)), Refused::Rule("wraps"));
    assert_eq!(take(at(ORG, 2, 1, 2)), Refused::Rule("epoch"));
    assert_eq!(take(at([9; 16], 1, 1, 2)), Refused::Rule("position"));
    assert_eq!(take(at(ORG, 1, 99, 2)), Refused::Rule("unlisted"));
    let mut forged = good.clone();
    forged.op.signature.ed25519[0] ^= 1;
    assert_eq!(take(forged), Refused::Rule("signature"));
    let linked = entry(ORG, 1, 1, &pc(1), good.op.op.clone(), clear(2, Some(0)));
    assert_eq!(take(linked), Refused::Rule("back link"));
    let confirm = Op::Team(TeamOp::Confirm { device: [1; 16] });
    let not_one = entry(ORG, 1, 1, &pc(1), confirm, clear(0, None));
    assert_eq!(take(not_one), Refused::Rule("kind"));
}

#[test]
fn an_entry_that_is_not_signed_for_its_place_by_a_listed_computer_is_refused() {
    let mut log = TeamLog::new();
    assert_eq!(log.send(&pc(3), rotate(2), 2), refused("unlisted"));
    assert_eq!(log.send(&pc(99), rotate(2), 2), refused("recovery key"));

    let elsewhere = log.entry(&pc(1), rotate(2), clear(2, Some(1)));
    log.seq += 1;
    let mut moved = log.entry(&pc(1), rotate(2), clear(2, Some(1)));
    moved.op = elsewhere.op;
    assert_eq!(log.apply(&moved), refused("signature"));

    for half in [0, 1] {
        let mut broken = log.entry(&pc(1), rotate(2), clear(2, Some(1)));
        match half {
            0 => broken.op.signature.ed25519[0] ^= 1,
            _ => broken.op.signature.ml_dsa[0] ^= 1,
        }
        assert_eq!(log.apply(&broken), refused("signature"));
    }

    let again = genesis(&pc(1), &pc(99));
    let Op::Team(op) = again.op.op else {
        unreachable!()
    };
    let again = log.entry(&pc(1), op, again.clear);
    assert_eq!(log.apply(&again), refused("genesis"));

    let folder = Op::Folder(FolderOp::NewEpoch { epoch: 2 });
    let folder = entry(ORG, log.seq + 1, 2, &pc(1), folder, clear(0, None));
    assert_eq!(log.apply(&folder), refused("kind"));
    assert_eq!(log.team.epoch(), 1);
}

#[test]
fn a_genesis_is_the_first_entry_and_no_entry_of_another_log_is_taken() {
    let good = genesis(&pc(1), &pc(99));
    for (seq, prev) in [(2, [0; 32]), (1, [1; 32])] {
        let mut position = good.position;
        (position.seq, position.prev) = (seq, prev);
        let op = good.op.op.clone();
        let signed = SignedOp::new(op, good.op.by, &pc(1).key, &position, &good.clear);
        let taken = Team::from_genesis(&signed, &position, &good.clear, good.hash, good.author);
        assert_eq!(taken.map(drop), Err(Refused::Rule("position")));
    }
    let mut log = TeamLog::new();
    for foreign in [0, 1] {
        let mut e = log.entry(&pc(1), rotate(2), clear(2, Some(1)));
        match foreign {
            0 => e.position.org = [9; 16],
            _ => e.position.log = [9; 16],
        }
        e.op = SignedOp::new(e.op.op, e.op.by, &pc(1).key, &e.position, &e.clear);
        assert_eq!(log.apply(&e), refused("position"));
    }
    let mut other_suite = clear(2, Some(1));
    other_suite.back.as_mut().unwrap()[0] = 2;
    let e = log.entry(&pc(1), rotate(2), other_suite);
    assert_eq!(log.apply(&e), refused("back link"));
}

#[test]
fn an_entry_at_an_old_seq_or_off_the_chain_is_refused() {
    let mut log = TeamLog::new();
    let first = log.entry(&pc(1), rotate(2), clear(2, Some(1)));
    log.apply(&first).unwrap();
    assert_eq!(log.apply(&first), refused("position"));
    let mut off = entry(ORG, 3, 3, &pc(1), Op::Team(rotate(3)), clear(2, Some(2)));
    off.position.prev = [5; 32];
    off.op = SignedOp::new(off.op.op, off.op.by, &pc(1).key, &off.position, &off.clear);
    assert_eq!(log.apply(&off), refused("position"));
}

#[test]
fn a_team_knows_that_one_it_let_go_holds_its_key_until_it_rotates() {
    let mut log = TeamLog::new();
    log.send(&pc(1), change(add(CY, &pc(2))), 1).unwrap();
    assert!(!log.team.left_in_epoch());
    log.send(&pc(1), change(remove(&pc(2))), 0).unwrap();
    assert!(log.team.left_in_epoch());
    log.send(&pc(1), rotate(2), 2).unwrap();
    assert!(!log.team.left_in_epoch());
    log.send(&pc(1), change(kit(&pc(98))), 1).unwrap();
    assert!(log.team.left_in_epoch());
}

/// The operation's signature holds, and another computer's access key sent it.
#[test]
fn an_operation_is_taken_only_from_the_computer_that_signed_it() {
    let sent_by = |mut e: Entry, n: u8| {
        e.author = pc(n).device.access;
        e
    };
    let first = sent_by(genesis(&pc(1), &pc(99)), 99);
    let made = Team::from_genesis(
        &first.op,
        &first.position,
        &first.clear,
        first.hash,
        first.author,
    );
    assert_eq!(made.map(drop), Err(Refused::Rule("author")));
    for signer in [1, 99] {
        let mut log = TeamLog::new();
        let replace = change(kit(&pc(98)));
        let e = log.entry(&pc(signer), replace, clear(1, None));
        let other = if signer == 1 { 99 } else { 1 };
        assert_eq!(log.apply(&sent_by(e, other)), refused("author"));
        let e = log.entry(&pc(signer), change(kit(&pc(98))), clear(1, None));
        log.apply(&e).unwrap();
    }

    // An approval the kit signed comes from an owner's computer, and from no one else's.
    let mut log = TeamLog::new();
    log.send(&pc(1), change(add(CY, &pc(2))), 1).unwrap();
    let ask = TeamOp::Propose {
        ops: vec![role(CY, Role::Owner)],
    };
    let asked = log.send(&pc(1), ask, 0).unwrap();
    let yes = || TeamOp::Approve {
        proposals: vec![asked],
    };
    let confirm = TeamOp::Confirm {
        device: pc(2).device.id,
    };
    log.send(&pc(1), confirm, 0).unwrap();
    // The second of the owner's own computers has not been confirmed.
    log.send(&pc(1), change(add(ADA, &pc(3))), 1).unwrap();
    for other in [2, 3, 99] {
        let e = log.entry(&pc(99), yes(), clear(0, None));
        assert_eq!(log.apply(&sent_by(e, other)), refused("author"));
    }
    log.send(&pc(99), yes(), 0).unwrap();
}

#[test]
fn an_epoch_is_its_entrys_and_only_goes_up() {
    let mut log = TeamLog::new();
    assert_eq!(log.send(&pc(1), rotate(1), 2), refused("epoch"));
    let op = Op::Team(rotate(2));
    let mismatch = entry(ORG, log.seq + 1, 3, &pc(1), op, clear(2, Some(1)));
    assert_eq!(log.apply(&mismatch), refused("epoch"));
    for wraps in [1, 3] {
        assert_eq!(log.send(&pc(1), rotate(2), wraps), refused("wraps"));
    }
    for from in [None, Some(0), Some(2)] {
        let e = log.entry(&pc(1), rotate(2), clear(2, from));
        assert_eq!(log.apply(&e), refused("back link"), "{from:?}");
    }
    let e = log.entry(&pc(1), add_cy(), clear(1, Some(1)));
    assert_eq!(log.apply(&e), refused("back link"));
    let ahead = entry(
        ORG,
        log.seq + 1,
        2,
        &pc(1),
        Op::Team(add_cy()),
        clear(1, None),
    );
    assert_eq!(log.apply(&ahead), refused("epoch"));
    log.ok(&pc(1), rotate(5), 2);
    assert_eq!(log.team.epoch(), 5);
}

#[test]
fn an_epoch_that_leaves_no_room_to_rotate_is_refused() {
    let mut log = TeamLog::new();
    // The numbers themselves, so a change to either bound is seen.
    let most = u32::MAX / 2;
    for epoch in [0, 1, u32::MAX, most + 1] {
        assert_eq!(log.send(&pc(1), rotate(epoch), 2), refused("epoch"));
    }
    log.ok(&pc(1), rotate(most), 2);
    for epoch in [0, most, most + 65, u32::MAX] {
        assert_eq!(log.send(&pc(1), rotate(epoch), 2), refused("epoch"));
    }
    log.ok(&pc(1), rotate(most + 1), 2);
    log.ok(&pc(1), rotate(most + 65), 2);
}

/// The clear part a caller makes opens to the key for each recipient, and links the one before.
#[test]
fn a_clear_part_wraps_the_key_to_each_recipient_and_links_the_last() {
    let (org, log, key, old) = (ORG, [3; 16], EpochKey::random(), EpochKey::random());
    let to = [pc(1).device.wrap, pc(2).device.wrap];
    let clear = Clear::new(org, log, 4, &key, Some((2, &old)), &to).unwrap();
    let kind = WrapKind::LogKey;
    let ctx = WrapCtx {
        kind,
        org,
        log,
        epoch: 4,
    };
    for (at, n) in [1, 2].into_iter().enumerate() {
        let secret = pc(n).seed.wrap_key(ORG).0;
        let opened = unwrap(&secret, &ctx, &clear.wraps[at]).unwrap();
        assert_eq!(opened[..], key.to_bytes()[..]);
    }
    let back = BackCtx { org, log, epoch: 4 };
    let (from, linked) = open_back_link(&key, &back, &clear.back.unwrap()).unwrap();
    assert_eq!((from, linked.to_bytes()), (2, old.to_bytes()));
    let none = Clear::new(org, log, 1, &key, None, &to).unwrap();
    assert!(none.back.is_none());
}
