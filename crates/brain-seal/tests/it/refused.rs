//! What the roster says when it will not take an entry, and the one rule of its frozen interface
//! that has a body already.

use brain_seal::{
    Act, ActorKind, Change, Changes, Clear, DeviceSeed, Error, Folder, Position, Refused,
    SignedChanges,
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

/// A `Folder` with no state yet is a value of no size, so a zeroed one is a real one. The assert
/// fails the day it gains a field, and the test then builds its folder with `Folder::create`.
fn folder_before_it_has_state() -> Folder {
    assert_eq!(size_of::<Folder>(), 0);
    // SAFETY: a value of size 0 has no bytes to be wrong.
    unsafe { std::mem::zeroed() }
}

#[test]
fn a_batch_of_none_or_over_two_hundred_is_refused_by_the_folder() {
    let folder = folder_before_it_has_state();
    for n in [0, 201] {
        assert_eq!(
            folder.verify_changes(&batch(n), &position(), &Clear::default()),
            Err(Refused::Rule("changes count"))
        );
    }
}
