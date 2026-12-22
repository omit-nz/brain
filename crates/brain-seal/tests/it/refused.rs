//! What the roster says when it will not take an entry, and the one rule of its frozen interface
//! that has a body already.

use brain_seal::codes::{JoinCodes, Number, commit};
use brain_seal::join::{Asked, Reveal};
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
        act: Act::Canary {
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

fn member(n: u8, right: Held) -> Member {
    let (seed, org) = (DeviceSeed::from_bytes(&[n; 32]), position().org);
    Member {
        device: [n; 16],
        computer: "desk".into(),
        identity: seed.identity(org).public(),
        wrap: seed.wrap_key(org).1,
        access: [n; 32],
        right,
        not_after: None,
    }
}

/// The smallest folder: the computer that made it, and the kit.
fn a_folder() -> Folder {
    let key = DeviceSeed::from_bytes(&[0x51; 32]).identity(position().org);
    let op = Op::Folder(FolderOp::Create {
        name: "notes".into(),
        members: vec![member(0x51, Held::Admin), member(0x99, Held::Recover)],
    });
    let at = Position {
        epoch: 1,
        seq: 1,
        prev: [0; 32],
        ..position()
    };
    let clear = Clear {
        wraps: vec![vec![0]; 2],
        back: None,
    };
    let signed = SignedOp::new(op, [0x51; 16], &key, &at, &clear);
    Folder::create(&signed, &at, &clear, [1; 32], &Anchor::Pinned([1; 32])).expect("a create")
}

#[test]
fn a_batch_of_none_or_over_two_hundred_is_refused_by_the_folder() {
    let folder = a_folder();
    for n in [0, 201] {
        assert_eq!(
            folder.verify_changes(&batch(n), &position(), &Clear::default()),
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

/// The two signatures of a commitment and the codes, which Task 10 filled in without changing.
#[test]
fn the_commitment_and_the_codes_keep_their_signatures() {
    let _: fn(&Device, &WrapPublic, Option<&str>, &Number) -> [u8; 32] = commit;
    let _: fn(&Reveal, &Asked, &[u8; 32], &Number) -> brain_seal::Result<JoinCodes> = Reveal::check;
}
