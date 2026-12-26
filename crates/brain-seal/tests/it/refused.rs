//! What the roster says when it will not take an entry, and the one rule of its frozen interface
//! that has a body already.

use brain_seal::codes::{JoinCodes, Number, commit, join_codes};
use brain_seal::join::{Challenge, Reveal};
use brain_seal::{
    Act, ActorKind, Anchor, Change, Changes, Clear, Device, DeviceSeed, EpochKey, Error, Folder,
    FolderOp, Held, Id, Logged, Member, Op, Position, Refused, SignedChanges, SignedOp, Team,
    WrapPublic, log_keys,
};

#[test]
fn a_seal_error_is_the_rule_that_refused() {
    let rules = [
        (Error::Suite, "suite"),
        (Error::Malformed, "malformed"),
        (Error::Hash, "hash"),
        (Error::Commitment, "commitment"),
        (Error::Open, "open"),
        (Error::Signature, "signature"),
        (Error::Decapsulation, "decapsulation"),
    ];
    for (error, rule) in rules {
        assert_eq!(Refused::from(error), Refused::Rule(rule));
    }
    assert_ne!(Refused::NotYet, Refused::Rule("signature"));
}

fn position() -> Position {
    Position {
        org: [0x22; 16],
        log: [0x33; 16],
        seq: 5,
        prev: [0x44; 32],
        epoch: 7,
    }
}

fn batch(n: usize) -> SignedChanges {
    let change = Change {
        actor: ActorKind::Unrecorded,
        act: Act::Probe {
            file: [0xf4; 16],
            blob: [0xb2; 32],
        },
    };
    let changes = Changes {
        device: [0x51; 16],
        at_ms: 1,
        changes: vec![change; n],
    };
    let key = DeviceSeed::from_bytes(&[0x11; 32]).identity([0x22; 16]);
    SignedChanges::new(changes, &key, &position(), &Clear::default())
}

/// The smallest folder: one computer, which made it.
fn a_folder() -> Folder {
    let seed = DeviceSeed::from_bytes(&[0x11; 32]);
    let org = position().org;
    let key = seed.identity(org);
    let member = Member {
        device: [0x51; 16],
        computer: "desk".into(),
        identity: key.public(),
        wrap: seed.wrap_key(org).1,
        access: [0x65; 32],
        right: Held::Admin,
        not_after: None,
    };
    let op = Op::Folder(FolderOp::Create {
        name: "notes".into(),
        members: vec![member],
    });
    let at = Position {
        epoch: 1,
        seq: 1,
        prev: [0; 32],
        ..position()
    };
    let clear = Clear {
        wraps: vec![vec![0]],
        back: None,
    };
    let signed = SignedOp::new(op, [0x51; 16], &key, &at, &clear);
    Folder::create(
        &signed,
        &at,
        &clear,
        [1; 32],
        [0x65; 32],
        &Anchor::Pinned([1; 32]),
    )
    .expect("a create")
}

#[test]
fn a_batch_of_none_or_over_two_hundred_is_refused_by_the_folder() {
    let folder = a_folder();
    for n in [0, 201] {
        assert_eq!(
            folder.verify_changes(&batch(n), &position(), &Clear::default(), [0; 32]),
            Err(Refused::Rule("changes count"))
        );
    }
}

/// `brain-sync` names a folder's log and a team's organisation from the state, which holds both.
#[test]
fn a_folder_and_a_team_name_their_log_and_organisation() {
    let _: fn(&Folder) -> Id = Folder::log;
    let _: fn(&Team) -> Id = Team::org;
}

/// A folder `Create` by a signer the team log does not list yet is held, not refused for good, and
/// only `Refused` can say so.
#[test]
fn reading_the_keys_of_a_log_can_hold_it() {
    type Keys = Result<Vec<(u32, EpochKey)>, Refused>;
    let _: fn(&[Logged], &DeviceSeed, Id, &Anchor) -> Keys = log_keys;
}

/// The layouts of a challenge, a reveal and the numbers in a commitment are Task 10's, so nothing
/// outside this crate can name one yet: a value of no size has no field to name.
#[test]
fn the_layouts_of_joining_are_not_frozen_yet() {
    assert_eq!(size_of::<Challenge>(), 0);
    assert_eq!(size_of::<Reveal>(), 0);
    assert_eq!(size_of::<Number>(), 0);
    let _: fn(&Device, &WrapPublic, Option<&str>, &Number) -> [u8; 32] = commit;
    let _: fn(Id, &Device, &WrapPublic, &Number, &Number) -> JoinCodes = join_codes;
}
