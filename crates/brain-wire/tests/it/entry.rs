use brain_wire::*;

use crate::signer;

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

const HEADER: &str = "0000000e627261696e20656e7472792076310102020202020202020202020202020202030303030303030303030303030303030000000000000004050505050505050505050505050505050505050505050505050505050505050500000006ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c000000010808080808080808080808080808080808080808080808080808080808080808";
const ENTRY_TAIL: &str = "000000067365616c6564e781fda71ee28f207bb67e465b1b169c73709cffa502288e1f9d97bab86e378f5cd66d89ad8faeec4d68c2e84dcaaaff6875f24d7390eabad0ff41ea4fc7de08";
const ENTRY_HASH: &str = "b565c7ea691f712cdbc901803140539693a6de77d0bd00f3794cc3f899a4ba25";

fn entry() -> Entry {
    let mut e = Entry {
        owner_set: None,
        suite: 1,
        org: Id([2; 16]),
        log: Id([3; 16]),
        seq: 4,
        prev: [5; 32],
        epoch: 6,
        author: signer(7).verifying_key().to_bytes(),
        blobs: vec![[8; 32]],
        payload: b"sealed".to_vec(),
        signature: [0; 64],
    };
    e.sign(&signer(7));
    e
}

#[test]
fn an_entry_matches_its_vector() {
    let e = entry();
    assert_eq!(e.header_bytes(), unhex(HEADER));
    assert_eq!(e.to_bytes(), unhex(&format!("{HEADER}{ENTRY_TAIL}")));
    assert_eq!(e.hash().to_vec(), unhex(ENTRY_HASH));
}

#[test]
fn an_entry_round_trips_and_verifies() {
    let e = entry();
    let bytes = e.to_bytes();
    assert_eq!(Entry::from_bytes(&bytes).unwrap(), e);
    assert_eq!(e.verify(), Ok(()));
    for at in 0..bytes.len() {
        let mut changed = bytes.clone();
        changed[at] ^= 1;
        let taken = Entry::from_bytes(&changed).and_then(|e| e.verify());
        assert!(taken.is_err(), "byte {at} changed and the entry was taken");
    }
    for end in 0..bytes.len() {
        assert!(Entry::from_bytes(&bytes[..end]).is_err(), "cut at {end}");
    }
    let mut longer = bytes;
    longer.push(0);
    assert_eq!(Entry::from_bytes(&longer), Err(Refused::Malformed));
}

#[test]
fn an_entry_of_an_unknown_suite_is_refused() {
    for suite in [0, 2] {
        let mut e = entry();
        e.suite = suite;
        e.sign(&signer(7));
        assert_eq!(e.verify(), Err(Refused::Malformed));
        assert_eq!(Entry::from_bytes(&e.to_bytes()), Err(Refused::Malformed));
    }
}

#[test]
fn a_length_that_would_wrap_is_refused() {
    let bytes = entry().to_bytes();
    // The domain's length, the blob count and the payload's length.
    for at in [0, 127, 163] {
        let mut changed = bytes.clone();
        changed[at..at + 4].copy_from_slice(&u32::MAX.to_be_bytes());
        assert_eq!(Entry::from_bytes(&changed), Err(Refused::Malformed));
    }
}

#[test]
fn a_head_takes_only_the_next_entry() {
    let first = Entry {
        seq: 1,
        prev: [0; 32],
        ..entry()
    };
    let second = Entry {
        seq: 2,
        prev: first.hash(),
        ..entry()
    };
    let mut head = Head::default();
    for wrong in [
        Entry {
            seq: 2,
            ..first.clone()
        },
        Entry {
            prev: [1; 32],
            ..first.clone()
        },
    ] {
        assert_eq!(head.extend(&wrong), Err(Refused::Conflict));
        assert_eq!(head, Head::default());
    }
    head.extend(&first).unwrap();
    assert_eq!(head.extend(&first), Err(Refused::Conflict));
    head.extend(&second).unwrap();
    assert_eq!(
        head,
        Head {
            seq: 2,
            hash: second.hash()
        }
    );
}

#[test]
fn a_head_at_the_last_sequence_takes_nothing() {
    let mut head = Head {
        seq: u64::MAX,
        hash: [5; 32],
    };
    let again = Entry { seq: 0, ..entry() };
    assert_eq!(head.extend(&again), Err(Refused::Conflict));
}

#[test]
fn an_id_has_one_spelling() {
    let id = Id([0xab; 16]);
    assert_eq!(id.hex(), "ab".repeat(16));
    assert_eq!(Id::parse(&id.hex()), Ok(id));
    for wrong in [
        "AB".repeat(16),
        "q6urq6urq6urq6urq6urqw".into(),
        "a".repeat(31),
        "a".repeat(33),
        "+f".repeat(16),
        "é".repeat(16),
    ] {
        assert_eq!(Id::parse(&wrong), Err(Refused::Malformed), "{wrong}");
    }
}

#[test]
fn every_refusal_has_its_code() {
    use Refused as R;
    for (refused, status, code) in [
        (R::Stale, 401, Code::Clock),
        (R::BadSignature, 401, Code::Bad),
        (R::Replayed, 401, Code::Bad),
        (R::BadTicket, 401, Code::Ticket),
        (R::TicketExpired, 401, Code::Ticket),
        (R::Unlisted, 403, Code::Unlisted),
        (R::Conflict, 409, Code::Conflict),
        (R::TooLarge, 413, Code::TooLarge),
        (R::Rate, 429, Code::Rate),
        (R::Malformed, 400, Code::Bad),
        (R::Gone, 410, Code::Gone),
        (R::NotFound, 404, Code::NotFound),
    ] {
        assert_eq!((refused.status(), refused.code()), (status, code));
    }
    for (tag, code) in [
        Code::Clock,
        Code::Ticket,
        Code::Unlisted,
        Code::Conflict,
        Code::TooLarge,
        Code::Rate,
        Code::Bad,
        Code::Gone,
        Code::NotFound,
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(code.to_bytes(), [tag as u8]);
        assert_eq!(Code::from_bytes(&[tag as u8]), Ok(code));
    }
    assert_eq!(Code::from_bytes(&[9]), Err(Refused::Malformed));
}

#[test]
fn a_right_has_one_encoding() {
    for (right, bytes) in [
        (Right::Read, vec![0]),
        (Right::Write, vec![1]),
        (Right::Admin, vec![2]),
        (Right::Recover, vec![3]),
        (
            Right::Removed {
                until_seq: 258,
                hash: [0xbb; 32],
            },
            [&[4, 0, 0, 0, 0, 0, 0, 1, 2][..], &[0xbb; 32]].concat(),
        ),
    ] {
        assert_eq!(right.to_bytes(), bytes);
        assert_eq!(Right::from_bytes(&bytes), Ok(right));
    }
    assert_eq!(Right::from_bytes(&[5]), Err(Refused::Malformed));
}

#[test]
fn a_signature_made_without_a_key_is_refused() {
    // The identity point as author, and as the signature's point with a zero scalar, holds for any
    // message unless verification is strict.
    let mut identity = [0; 32];
    identity[0] = 1;
    let mut signature = [0; 64];
    signature[0] = 1;
    let forged = Entry {
        author: identity,
        signature,
        ..entry()
    };
    assert_eq!(forged.verify(), Err(Refused::BadSignature));
}

#[test]
fn a_head_and_a_string_have_one_encoding() {
    let head = Head {
        seq: 1,
        hash: [0xaa; 32],
    };
    let bytes = [&[0, 0, 0, 0, 0, 0, 0, 1][..], &[0xaa; 32]].concat();
    assert_eq!(head.to_bytes(), bytes);
    assert_eq!(Head::from_bytes(&bytes), Ok(head));

    let text = String::from("\u{e9}");
    assert_eq!(text.to_bytes(), [0, 0, 0, 2, 0xc3, 0xa9]);
    assert_eq!(String::from_bytes(&[0, 0, 0, 2, 0xc3, 0xa9]), Ok(text));
    assert_eq!(
        String::from_bytes(&[0, 0, 0, 1, 0xff]),
        Err(Refused::Malformed)
    );
}

#[test]
fn a_hostile_count_reserves_no_memory() {
    // Reserving for four billion of these would abort the process.
    let count = [0xff; 4];
    assert_eq!(
        Vec::<[u8; 65536]>::from_bytes(&count),
        Err(Refused::Malformed)
    );
    // Nor any time, when an item takes no bytes.
    assert_eq!(Vec::<[u8; 0]>::from_bytes(&count), Err(Refused::Malformed));
}
