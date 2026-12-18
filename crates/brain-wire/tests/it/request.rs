use brain_wire::*;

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
    for now in [1_061_000, 939_000] {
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
fn a_ticket_for_another_key_or_past_its_end_is_refused() {
    let trusted = signer(7).verifying_key();
    let t = Ticket::verify(TICKET, &trusted, 1_999_999).unwrap();
    assert_eq!((t.org, t.not_after_ms), (Id([2; 16]), 2_000_000));
    assert_eq!(
        Ticket::verify(TICKET, &signer(8).verifying_key(), 1),
        Err(Refused::BadTicket)
    );
    for now in [2_000_000, u64::MAX] {
        assert_eq!(
            Ticket::verify(TICKET, &trusted, now),
            Err(Refused::TicketExpired)
        );
    }
    let longer = TICKET.replacen("AAAAHoSA", "AAAAHoSB", 1);
    assert_eq!(
        Ticket::verify(&longer, &trusted, 1),
        Err(Refused::BadTicket)
    );
    for junk in ["", ".", "AgIC.AgIC"] {
        assert_eq!(Ticket::verify(junk, &trusted, 1), Err(Refused::BadTicket));
    }
    assert_eq!(Ticket::org_unverified(TICKET), Ok(Id([2; 16])));
    assert_eq!(Ticket::org_unverified("junk"), Err(Refused::BadTicket));
}
