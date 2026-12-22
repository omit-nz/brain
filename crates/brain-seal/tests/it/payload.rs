//! The payload of an entry and the two things it is signed as, against DESIGN.md.

use brain_seal::{
    Act, ActorKind, Approval, Canonical, Change, Changes, Clear, DeviceSeed, Error, FolderOp,
    IdentityKey, IdentitySignature, Op, Payload, Position, Sealed, SignedChanges, SignedOp, TeamOp,
};

use crate::control::assert_summary;
use crate::support::{array, vector};

const ORG: [u8; 16] = [0x22; 16];

fn position() -> Position {
    Position {
        org: ORG,
        log: [0x33; 16],
        seq: 5,
        prev: [0x44; 32],
        epoch: 7,
    }
}

fn clear() -> Clear {
    Clear {
        wraps: vec![vec![0x91; 8], vec![0x92; 4]],
        back: Some(vec![0x93; 6]),
    }
}

fn op() -> Op {
    Op::Team(TeamOp::NewEpoch {
        epoch: 7,
        void_from: None,
    })
}

fn changes() -> Changes {
    let change = |actor, act| Change { actor, act };
    Changes {
        device: [0x51; 16],
        at_ms: 123_456,
        changes: vec![
            change(
                ActorKind::Agent,
                Act::Put {
                    file: [0xf1; 16],
                    base: Some(3),
                    blob: [0xb1; 32],
                    path: "a/b.md".into(),
                },
            ),
            change(
                ActorKind::Unrecorded,
                Act::Move {
                    file: [0xf2; 16],
                    base: 4,
                    path: "c.md".into(),
                },
            ),
            change(
                ActorKind::Agent,
                Act::Delete {
                    file: [0xf3; 16],
                    base: 5,
                },
            ),
            change(
                ActorKind::Unrecorded,
                Act::Canary {
                    file: [0xf4; 16],
                    blob: [0xb2; 32],
                },
            ),
            change(
                ActorKind::Agent,
                Act::Put {
                    file: [0xf5; 16],
                    base: None,
                    blob: [0xb1; 32],
                    path: "new.md".into(),
                },
            ),
        ],
    }
}

/// The signature the independent program made, the suite byte first.
fn signature(name: &str) -> IdentitySignature {
    IdentitySignature::from_bytes(&vector(name)).unwrap()
}

fn fake() -> IdentitySignature {
    let mut bytes = vec![1];
    bytes.extend([0x81; 64]);
    bytes.extend([0x82; 3309]);
    IdentitySignature::from_bytes(&bytes).unwrap()
}

fn key() -> IdentityKey {
    DeviceSeed::from_bytes(&array("device_seed")).identity(ORG)
}

fn signed_op(signature: IdentitySignature) -> SignedOp {
    SignedOp {
        op: op(),
        by: [0x51; 16],
        signature,
        approvals: Vec::new(),
    }
}

fn signed_changes(signature: IdentitySignature) -> SignedChanges {
    SignedChanges {
        changes: changes(),
        signature,
    }
}

/// The fake one with `n` approvals.
fn approved(n: usize) -> SignedOp {
    let yes = Approval {
        by: [0x56; 16],
        signature: fake(),
    };
    SignedOp {
        approvals: vec![yes; n],
        ..signed_op(fake())
    }
}

#[test]
fn every_payload_part_has_the_encoding_design_writes() {
    assert_eq!(position().to_bytes(), vector("position"));
    assert_eq!(clear().to_bytes(), vector("clear"));
    assert_eq!(changes().to_bytes(), vector("changes"));
    let payload = Payload {
        clear: clear(),
        sealed: vec![0xa1; 10],
    };
    assert_eq!(payload.to_bytes(), vector("payload"));
    assert_summary("signed_op.fake", &signed_op(fake()).to_bytes());
    assert_summary("signed_op.approved", &approved(1).to_bytes());
    assert_summary("signed_changes.fake", &signed_changes(fake()).to_bytes());
    assert_summary("sealed.op", &Sealed::Op(signed_op(fake())).to_bytes());
    assert_summary(
        "sealed.changes",
        &Sealed::Changes(signed_changes(fake())).to_bytes(),
    );
}

#[test]
fn a_signature_made_elsewhere_verifies_in_its_place() {
    let public = key().public();
    let by_op = signed_op(signature("signed_op.signature"));
    assert_eq!(by_op.verify(&public, &position(), &clear()), Ok(()));
    let by_changes = signed_changes(signature("signed_changes.signature"));
    assert_eq!(by_changes.verify(&public, &position(), &clear()), Ok(()));
}

#[test]
fn a_signature_made_here_signs_what_the_other_program_signed() {
    let op = SignedOp::new(op(), [0x51; 16], &key(), &position(), &clear());
    let elsewhere = signature("signed_op.signature");
    // Ed25519 is deterministic; ML-DSA is hedged, so only the Ed25519 half is compared.
    assert_eq!(op.signature.ed25519, elsewhere.ed25519);
    assert_eq!(op.verify(&key().public(), &position(), &clear()), Ok(()));
    let changes = SignedChanges::new(changes(), &key(), &position(), &clear());
    assert_eq!(
        changes.signature.ed25519,
        signature("signed_changes.signature").ed25519
    );
    assert_eq!(
        changes.verify(&key().public(), &position(), &clear()),
        Ok(())
    );
}

#[test]
fn a_signature_holds_only_in_its_place_and_for_its_body() {
    let public = key().public();
    let moved = |edit: fn(&mut Position)| {
        let mut place = position();
        edit(&mut place);
        place
    };
    let places = [
        moved(|p| p.org[0] ^= 1),
        moved(|p| p.log[0] ^= 1),
        moved(|p| p.seq += 1),
        moved(|p| p.prev[0] ^= 1),
        moved(|p| p.epoch += 1),
    ];
    let mut clears = vec![
        Clear::default(),
        Clear {
            back: None,
            ..clear()
        },
    ];
    clears.push(Clear {
        wraps: vec![vec![0x92; 4], vec![0x91; 8]],
        ..clear()
    });
    let op = SignedOp::new(op(), [0x51; 16], &key(), &position(), &clear());
    let by = SignedOp {
        by: [0x52; 16],
        ..op.clone()
    };
    let body = SignedOp {
        op: Op::Folder(FolderOp::NewEpoch {
            epoch: 7,
            void_from: None,
        }),
        ..op.clone()
    };
    let changes = SignedChanges::new(changes(), &key(), &position(), &clear());
    let mut other = changes.clone();
    other.changes.at_ms += 1;
    for place in places {
        assert_eq!(op.verify(&public, &place, &clear()), Err(Error::Signature));
        assert_eq!(
            changes.verify(&public, &place, &clear()),
            Err(Error::Signature)
        );
    }
    for clear in clears {
        assert_eq!(
            op.verify(&public, &position(), &clear),
            Err(Error::Signature)
        );
        assert_eq!(
            changes.verify(&public, &position(), &clear),
            Err(Error::Signature)
        );
    }
    assert_eq!(
        by.verify(&public, &position(), &clear()),
        Err(Error::Signature)
    );
    assert_eq!(
        body.verify(&public, &position(), &clear()),
        Err(Error::Signature)
    );
    assert_eq!(
        other.verify(&public, &position(), &clear()),
        Err(Error::Signature)
    );
}

#[test]
fn an_operations_signature_is_not_a_batch_of_changes_signature() {
    // The same bytes under the other domain: the batch's message is not the operation's.
    let op = SignedOp::new(op(), [0x51; 16], &key(), &position(), &clear());
    let as_changes = signed_changes(op.signature);
    assert_eq!(
        as_changes.verify(&key().public(), &position(), &clear()),
        Err(Error::Signature)
    );
}

#[test]
fn an_approval_signs_what_the_operation_does_and_fits_no_other() {
    let place = position();
    let public = key().public();
    let mut op = SignedOp::new(op(), [0x51; 16], &key(), &place, &clear());
    op.approve([0x56; 16], &key(), &place, &clear());
    let made = op.approvals[0].clone();
    let elsewhere = Approval {
        by: [0x56; 16],
        signature: signature("approval.signature"),
    };
    // Ed25519 is deterministic; ML-DSA is hedged, so only the Ed25519 half is compared.
    assert_eq!(made.signature.ed25519, elsewhere.signature.ed25519);
    for approval in [&made, &elsewhere] {
        assert_eq!(
            op.verify_approval(approval, &public, &place, &clear()),
            Ok(())
        );
    }
    let next = Position { seq: 6, ..place };
    let other_signer = SignedOp {
        by: [0x52; 16],
        ..op.clone()
    };
    let as_approval = Approval {
        signature: op.signature.clone(),
        ..made.clone()
    };
    let refused = [
        op.verify_approval(&made, &public, &next, &clear()),
        op.verify_approval(&made, &public, &place, &Clear::default()),
        other_signer.verify_approval(&made, &public, &place, &clear()),
        op.verify_approval(&as_approval, &public, &place, &clear()),
    ];
    assert_eq!(refused, [Err(Error::Signature); 4]);
    // Nor is an approval the operation's own signature.
    op.signature = made.signature;
    assert_eq!(op.verify(&public, &place, &clear()), Err(Error::Signature));
}

#[test]
fn an_operation_holds_at_most_two_approvals() {
    for n in 0..=2 {
        let op = approved(n);
        assert_eq!(SignedOp::from_bytes(&op.to_bytes()), Ok(op));
    }
    let three = approved(3).to_bytes();
    assert_eq!(SignedOp::from_bytes(&three), Err(Error::Malformed));
}

fn every_sealed() -> Vec<Sealed> {
    vec![
        Sealed::Op(signed_op(fake())),
        Sealed::Changes(signed_changes(fake())),
    ]
}

#[test]
fn every_payload_part_reads_back_and_refuses_what_is_not_it() {
    for sealed in every_sealed() {
        let bytes = sealed.to_bytes();
        assert_eq!(Sealed::from_bytes(&bytes), Ok(sealed));
        assert_eq!(
            Sealed::from_bytes(&bytes[..bytes.len() - 1]),
            Err(Error::Malformed)
        );
        assert_eq!(
            Sealed::from_bytes(&[&bytes[..], &[0]].concat()),
            Err(Error::Malformed)
        );
    }
    assert_eq!(Sealed::from_bytes(&[2]), Err(Error::Malformed));
    for clear in [Clear::default(), clear()] {
        let payload = Payload {
            clear,
            sealed: vec![1, 2, 3],
        };
        assert_eq!(Payload::from_bytes(&payload.to_bytes()), Ok(payload));
    }
    let mut suite = signed_op(fake()).to_bytes();
    let at = suite.len() - 3374 - 4;
    suite[at] = 0;
    assert_eq!(SignedOp::from_bytes(&suite), Err(Error::Suite));
}

#[test]
fn a_batch_holds_one_to_two_hundred_changes() {
    let batch = |n| Changes {
        changes: vec![changes().changes[3].clone(); n],
        ..changes()
    };
    for n in [1, 200] {
        assert_eq!(Changes::from_bytes(&batch(n).to_bytes()), Ok(batch(n)));
    }
    for n in [0, 201] {
        assert_eq!(
            Changes::from_bytes(&batch(n).to_bytes()),
            Err(Error::Malformed)
        );
    }
}
