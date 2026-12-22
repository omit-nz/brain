use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use brain_wire::*;
use ed25519_dalek::VerifyingKey;

use crate::signer;

const SIGNED_REQUEST: &str = "6kpsY-KcUgq-9VB7Ey7F-ZVHdq6-vnuSQh7qaRRG0iw.1000000.CQkJCQkJCQkJCQkJCQkJCQ.Qp7kzBTvvu3e3I4Zd_fswQhrLzj22GJkbfnh6tAi113iTrDjMIv6XLPXi8Td0nMoHOLF3n3X6iZ-Vl_kFPFMCg";

fn request(signature: &str) -> Request {
    Request {
        method: Method::Post,
        path: "/v1/o/02/l/03/entries".into(),
        headers: vec![(SIGNATURE_HEADER.into(), signature.into())],
        body: b"body".to_vec(),
    }
}

#[test]
fn a_signed_request_matches_its_vector() {
    let signed = sign_request(&signer(7), &request(""), 1_000_000, [9; 16]);
    assert_eq!(signed, SIGNED_REQUEST);
}

#[test]
fn a_request_is_bound_to_method_path_body_time_and_nonce() {
    let key = signer(7).verifying_key().to_bytes();
    let good = request(SIGNED_REQUEST);
    for now in [1_000_000, 1_000_000 + FRESH_MS, 1_000_000 - FRESH_MS] {
        assert_eq!(verify_request(&good, now), Ok((key, [9; 16])));
    }
    for now in [1_000_001 + FRESH_MS, 999_999 - FRESH_MS] {
        assert_eq!(verify_request(&good, now), Err(Refused::Stale));
    }
    let parts: Vec<&str> = SIGNED_REQUEST.split('.').collect();
    let other_time = [parts[0], "1000001", parts[2], parts[3]].join(".");
    let other_nonce = [parts[0], parts[1], "CgoKCgoKCgoKCgoKCgoKCg", parts[3]].join(".");
    for changed in [
        Request {
            method: Method::Get,
            ..good.clone()
        },
        Request {
            path: "/v1/o/02/l/04/entries".into(),
            ..good.clone()
        },
        Request {
            body: b"bodY".to_vec(),
            ..good.clone()
        },
        request(&other_time),
        request(&other_nonce),
    ] {
        assert_eq!(
            verify_request(&changed, 1_000_000),
            Err(Refused::BadSignature)
        );
    }
}

#[test]
fn a_request_has_one_signature_header_with_one_spelling() {
    let mut cased = request(SIGNED_REQUEST);
    cased.headers[0].0 = "Brain-Signature".into();
    assert!(verify_request(&cased, 1_000_000).is_ok());

    let mut twice = request(SIGNED_REQUEST);
    twice.headers.push(twice.headers[0].clone());
    let mut none = request(SIGNED_REQUEST);
    none.headers.clear();
    for bad in [
        twice,
        none,
        request(&SIGNED_REQUEST.replace(".1000000.", ".01000000.")),
        request(&format!("{SIGNED_REQUEST}.")),
        request("a.b.c.d"),
        // The same nonce bytes spelled with stray trailing bits, and with padding.
        request(&SIGNED_REQUEST.replace("CQkJCQ.", "CQkJCR.")),
        request(&SIGNED_REQUEST.replace("CQkJCQ.", "CQkJCQ==.")),
    ] {
        assert_eq!(verify_request(&bad, 1_000_000), Err(Refused::BadSignature));
    }
}

const TICKET: &str = "AgICAgICAgICAgICAgICAgAAAAAAHoSA.eku_yNEAQrRPhITKumSCkadACfQtIVx7YWWq7ZhyOADrMd3iQJYKL-3urqY-WNX0IugvTKxeGaZBMQmvX8JBCg";

#[test]
fn a_ticket_matches_its_vector() {
    let t = Ticket {
        org: Id([2; 16]),
        not_after_ms: 2_000_000,
    };
    assert_eq!(t.sign(&signer(7)), TICKET);
}

#[test]
fn a_ticket_for_another_key_is_refused_and_its_end_is_the_callers() {
    let trusted = signer(7).verifying_key();
    let t = Ticket::verify(TICKET, &trusted).unwrap();
    assert_eq!((t.org, t.not_after_ms), (Id([2; 16]), 2_000_000));
    assert!(!t.ended(1_999_999));
    assert!(t.ended(2_000_000));
    assert!(t.ended(u64::MAX));
    assert_eq!(
        Ticket::verify(TICKET, &signer(8).verifying_key()),
        Err(Refused::BadTicket)
    );
    let longer = TICKET.replacen("AAAAHoSA", "AAAAHoSB", 1);
    assert_eq!(Ticket::verify(&longer, &trusted), Err(Refused::BadTicket));
    // Junk, and the same signature bytes spelled with stray trailing bits and with padding.
    let stray = format!("{}h", &TICKET[..TICKET.len() - 1]);
    let padded = format!("{TICKET}==");
    for bad in ["", ".", "AgIC.AgIC", &stray, &padded] {
        assert_eq!(Ticket::verify(bad, &trusted), Err(Refused::BadTicket));
    }
    assert_eq!(Ticket::org_unverified(TICKET), Ok(Id([2; 16])));
    assert_eq!(Ticket::org_unverified("junk"), Err(Refused::BadTicket));
    // Cut short anywhere, the signature included, it is no ticket.
    for n in 0..TICKET.len() {
        let cut = Ticket::org_unverified(&TICKET[..n]);
        assert_eq!(cut, Err(Refused::BadTicket), "{n}");
    }
}

#[test]
fn a_method_and_the_header_names_have_one_spelling() {
    for (method, tag) in [(Method::Get, 0), (Method::Post, 1), (Method::Delete, 2)] {
        assert_eq!(method.to_bytes(), [tag]);
        assert_eq!(Method::from_bytes(&[tag]), Ok(method));
    }
    assert_eq!(Method::from_bytes(&[3]), Err(Refused::Malformed));
    assert_eq!(SIGNATURE_HEADER, "brain-signature");
    assert_eq!(TICKET_HEADER, "brain-ticket");
    assert_eq!(FRESH_MS, 60_000);
}

/// The relay refuses past these and a client packs up to them, so each is spelled once, here.
#[test]
fn the_size_limits_of_a_relay_and_its_client_have_one_spelling() {
    assert_eq!(MOST_ENTRY_BYTES, 524_288);
    assert_eq!(MOST_BLOB_BYTES, 2_097_152);
    assert_eq!(MOST_BLOBS, 500);
    assert_eq!(MOST_RECEIPT_BYTES, 8192);
}

#[test]
fn a_request_or_ticket_signed_without_a_key_is_refused() {
    // The identity point as key, and as the signature's point with a zero scalar, holds for any
    // message unless verification is strict.
    let mut identity = [0; 32];
    identity[0] = 1;
    let mut signature = [0; 64];
    signature[0] = 1;
    let header = format!(
        "{}.1000000.{}.{}",
        B64.encode(identity),
        B64.encode([9; 16]),
        B64.encode(signature)
    );
    assert_eq!(
        verify_request(&request(&header), 1_000_000),
        Err(Refused::BadSignature)
    );
    let (ticket, _) = TICKET.split_once('.').unwrap();
    let forged = format!("{ticket}.{}", B64.encode(signature));
    let trusted = VerifyingKey::from_bytes(&identity).unwrap();
    assert_eq!(Ticket::verify(&forged, &trusted), Err(Refused::BadTicket));
}
