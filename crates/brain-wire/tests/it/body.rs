//! Every body's bytes, written out from the layout in the test.

use std::fmt::Debug;

use brain_wire::*;

use crate::signer;

/// `value` is exactly these parts, reads back from them, and from no more and no fewer.
fn one<T: Wire + PartialEq + Debug>(value: T, parts: &[&[u8]]) {
    let bytes = parts.concat();
    assert_eq!(value.to_bytes(), bytes, "{value:?}");
    assert_eq!(T::from_bytes(&bytes).as_ref(), Ok(&value));
    let longer = [&bytes[..], &[0]].concat();
    assert_eq!(T::from_bytes(&longer), Err(Refused::Malformed), "{value:?}");
    for end in 0..bytes.len() {
        assert!(T::from_bytes(&bytes[..end]).is_err(), "{value:?} at {end}");
    }
}

fn n(count: u32) -> [u8; 4] {
    count.to_be_bytes()
}

fn long(value: u64) -> [u8; 8] {
    value.to_be_bytes()
}

const A: [u8; 32] = [0xaa; 32];
const B: [u8; 32] = [0xbb; 32];
const LOG: Id = Id([3; 16]);
const HEAD: Head = Head { seq: 4, hash: B };

fn head() -> Vec<u8> {
    [&long(4)[..], &B].concat()
}

fn listed() -> Listed {
    Listed {
        key: A,
        right: Right::Write,
        not_after: Some(9),
    }
}

fn listed_bytes() -> Vec<u8> {
    [&A[..], &[1, 1], &long(9)].concat()
}

fn entry() -> Entry {
    let mut e = Entry {
        suite: SUITE,
        org: Id([2; 16]),
        log: LOG,
        seq: 1,
        prev: [0; 32],
        epoch: 1,
        author: signer(7).verifying_key().to_bytes(),
        blobs: vec![],
        payload: b"p".to_vec(),
        signature: [0; 64],
    };
    e.sign(&signer(7));
    e
}

#[test]
fn every_access_body_has_one_encoding() {
    one(listed(), &[&listed_bytes()]);
    one(
        Listed {
            not_after: None,
            ..listed()
        },
        &[&A, &[1, 0]],
    );
    one(
        AccessWrite {
            replaces: 5,
            epoch: 2,
            keys: vec![listed()],
        },
        &[&long(5), &n(2), &n(1), &listed_bytes()],
    );
    one(
        AccessState {
            version: 6,
            epoch: 2,
            keys: vec![listed()],
            number: 3,
        },
        &[&long(6), &n(2), &n(1), &listed_bytes(), &long(3)],
    );
    one(
        Cut {
            key: A,
            restore: true,
            version: 6,
        },
        &[&A, &[1], &long(6)],
    );
    one(
        Report {
            log: LOG,
            head: HEAD,
            access_version: 6,
            readers: vec![listed()],
        },
        &[&LOG.0, &head(), &long(6), &n(1), &listed_bytes()],
    );
}

#[test]
fn every_log_and_blob_body_has_one_encoding() {
    let e = entry();
    one(
        Commit {
            entries: vec![e.clone()],
            access: None,
        },
        &[&n(1), &e.to_bytes(), &[0]],
    );
    one(
        Commit {
            entries: vec![],
            access: Some(AccessWrite {
                replaces: 0,
                epoch: 1,
                keys: vec![],
            }),
        },
        &[&n(0), &[1], &long(0), &n(1), &n(0)],
    );
    one(
        Page {
            entries: vec![e.clone(), e.clone()],
            more: true,
        },
        &[&n(2), &e.to_bytes(), &e.to_bytes(), &[1]],
    );
    one(
        Conflicted {
            head: HEAD,
            version: 6,
        },
        &[&head(), &long(6)],
    );
    let blobs = vec![b"ab".to_vec(), vec![]];
    let blob_bytes = [&n(2)[..], &n(2), b"ab", &n(0)].concat();
    one(
        Blobs {
            blobs: blobs.clone(),
        },
        &[&blob_bytes],
    );
    one(Stored { hashes: vec![A] }, &[&n(1), &A]);
    one(Want { hashes: vec![A, B] }, &[&n(2), &A, &B]);
    one(
        Got {
            blobs,
            omitted: vec![B],
        },
        &[&blob_bytes, &n(1), &B],
    );
    one(
        ReceiptBody {
            sealed: b"r".to_vec(),
        },
        &[&n(1), b"r"],
    );
    one(
        Receipts {
            receipts: vec![(
                8,
                ReceiptBody {
                    sealed: b"r".to_vec(),
                },
            )],
            removed: vec![KeyAt {
                key: A,
                until_seq: 3,
                at_ms: 10,
            }],
            first_refused: vec![KeyAt {
                key: B,
                until_seq: 4,
                at_ms: 11,
            }],
        },
        &[
            &n(1),
            &long(8),
            &n(1),
            b"r",
            &n(1),
            &A,
            &long(3),
            &long(10),
            &n(1),
            &B,
            &long(4),
            &long(11),
        ],
    );
}

#[test]
fn every_socket_message_has_one_encoding() {
    one(ServerMsg::Challenge(A), &[&[0], &A]);
    one(
        ServerMsg::Heads(vec![(LOG, HEAD)]),
        &[&[1], &n(1), &LOG.0, &head()],
    );
    one(ServerMsg::Head(LOG, HEAD), &[&[2], &LOG.0, &head()]);
    let waiting = RecoveryState {
        release_ms: Some(9),
        number: 3,
    };
    one(ServerMsg::Recovery(waiting), &[&[3, 1], &long(9), &long(3)]);
    assert_eq!(ServerMsg::from_bytes(&[4]), Err(Refused::Malformed));
    one(
        Prove {
            key: A,
            signature: [0xcc; 64],
        },
        &[&A, &[0xcc; 64]],
    );
}

const PROVED: &str = "ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c895e9b12baf7eda9946b6abade7891a73d18c5ae4594e4d4f6343c0628e6d260b83012976df8e500cda5727b4c9b82535f40d675169641df918f550c5bc0ab0c";

#[test]
fn a_proof_is_bound_to_its_socket_challenge() {
    let proof = Prove::sign(&signer(7), [11; 32]);
    let hex: String = proof
        .to_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(hex, PROVED);
    assert_eq!(proof.verify([11; 32]), Ok(()));
    assert_eq!(proof.verify([12; 32]), Err(Refused::BadSignature));
    let other = Prove {
        key: signer(8).verifying_key().to_bytes(),
        ..proof
    };
    assert_eq!(other.verify([11; 32]), Err(Refused::BadSignature));
}

#[test]
fn every_join_message_has_one_encoding() {
    let request = JoinRequest {
        commitment: A,
        reply: b"rk".to_vec(),
    };
    let request_bytes = [&A[..], &n(2), b"rk"].concat();
    let challenge = JoinChallenge {
        sealed: b"ch".to_vec(),
    };
    let reveal = JoinReveal {
        sealed: b"rv".to_vec(),
    };
    let welcome = JoinWelcome {
        sealed: b"wl".to_vec(),
    };
    let done = JoinDone {
        proof: b"pf".to_vec(),
    };
    one(request.clone(), &[&request_bytes]);
    one(challenge.clone(), &[&n(2), b"ch"]);
    one(reveal.clone(), &[&n(2), b"rv"]);
    one(welcome.clone(), &[&n(2), b"wl"]);
    one(done.clone(), &[&n(2), b"pf"]);
    one(JoinRefuse, &[]);
    one(JoinOpened { n: 7 }, &[&long(7)]);

    let opened = JoinState {
        n: 7,
        key: B,
        request,
        opened_ms: 100,
        expires_ms: 700,
        refused: false,
        challenged: None,
        reveal: None,
        welcome: None,
        done: None,
    };
    let start = [&long(7)[..], &B, &request_bytes, &long(100), &long(700)].concat();
    one(opened.clone(), &[&start, &[0, 0, 0, 0, 0]]);
    let finished = JoinState {
        refused: true,
        challenged: Some(Challenged {
            by: A,
            at_ms: 101,
            challenge,
        }),
        reveal: Some(reveal),
        welcome: Some(welcome),
        done: Some(done),
        ..opened
    };
    let rest = [
        &[1, 1][..],
        &A,
        &long(101),
        &n(2),
        b"ch",
        &[1],
        &n(2),
        b"rv",
        &[1],
        &n(2),
        b"wl",
        &[1],
        &n(2),
        b"pf",
    ]
    .concat();
    one(finished.clone(), &[&start, &rest]);
    one(
        Joins {
            open: vec![finished],
        },
        &[&n(1), &start, &rest],
    );
}

#[test]
fn when_entries_arrived_has_one_encoding() {
    let arrival = Arrival {
        first: 2,
        last: 4,
        at_ms: 9,
    };
    one(
        Arrivals {
            arrivals: vec![arrival],
            more: true,
        },
        &[&n(1), &long(2), &long(4), &long(9), &[1]],
    );
}

#[test]
fn every_recovery_body_has_one_encoding() {
    one(RecoveryAct::Started, &[&[0]]);
    assert_eq!(RecoveryAct::from_bytes(&[1]), Err(Refused::Malformed));
    one(
        RecoveryState {
            release_ms: None,
            number: 3,
        },
        &[&[0], &long(3)],
    );
    one(
        RecoveryState {
            release_ms: Some(9),
            number: 3,
        },
        &[&[1], &long(9), &long(3)],
    );
}

#[test]
fn a_proof_made_without_a_key_is_refused() {
    // The identity point as key, and as the signature's point with a zero scalar, holds for any
    // challenge unless verification is strict.
    let mut key = [0; 32];
    key[0] = 1;
    let mut signature = [0; 64];
    signature[0] = 1;
    let forged = Prove { key, signature };
    assert_eq!(forged.verify([11; 32]), Err(Refused::BadSignature));
}

#[test]
fn a_hostile_body_is_refused() {
    // A count of four billion entries with none behind it.
    assert_eq!(Page::from_bytes(&n(u32::MAX)), Err(Refused::Malformed));
    assert_eq!(Want::from_bytes(&n(u32::MAX)), Err(Refused::Malformed));
    assert_eq!(Blobs::from_bytes(&n(u32::MAX)), Err(Refused::Malformed));
    // A flag or an option that is neither 0 nor 1.
    assert_eq!(bool::from_bytes(&[2]), Err(Refused::Malformed));
    let option = [&A[..], &[1, 2]].concat();
    assert_eq!(Listed::from_bytes(&option), Err(Refused::Malformed));
    let receipt = |len: u32| [&n(len)[..], &vec![0; len as usize]].concat();
    let most = MOST_RECEIPT_BYTES as u32;
    assert!(ReceiptBody::from_bytes(&receipt(most)).is_ok());
    assert_eq!(
        ReceiptBody::from_bytes(&receipt(most + 1)),
        Err(Refused::TooLarge)
    );
    // Refused on its count, before its bytes are read.
    assert_eq!(
        ReceiptBody::from_bytes(&n(most + 1)),
        Err(Refused::TooLarge)
    );
}
