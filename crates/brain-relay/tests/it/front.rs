//! What the Worker checks before it makes an object, and the arithmetic of its shell.

use std::cell::RefCell;
use std::convert::Infallible;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use brain_relay::carry::hash_of_key;
use brain_relay::edge::{
    body_cap, changed, check, front, got, limit_key, retry_after_ms, send_now,
};
use brain_relay::{Blob, What};
use brain_wire::{Head, Id, Method, Refused, Request, TICKET_HEADER, Ticket};

use crate::support::{FOLDER, NOW, ORG, key};

fn request(method: Method, org: Id, log: Id, tail: &str, ticket: Option<String>) -> Request {
    Request {
        method,
        path: format!("/v1/o/{}/l/{}{tail}", org.hex(), log.hex()),
        headers: ticket
            .into_iter()
            .map(|ticket| (TICKET_HEADER.to_uppercase(), ticket))
            .collect(),
        body: Vec::new(),
    }
}

fn ticket(org: Id, not_after_ms: u64, signer: u8) -> Option<String> {
    Some(Ticket { org, not_after_ms }.sign(&key(signer)))
}

fn checked(request: &Request) -> Result<What, Refused> {
    check(request, &key(7).verifying_key(), NOW).map(|route| route.what)
}

#[test]
fn a_request_with_a_ticket_for_its_organisation_is_admitted() {
    let req = request(
        Method::Post,
        ORG,
        FOLDER,
        "/entries",
        ticket(ORG, NOW + 1, 7),
    );
    assert_eq!(checked(&req), Ok(What::PostEntries));
}

#[test]
fn a_missing_forged_doubled_or_foreign_ticket_is_refused() {
    let at = |ticket| request(Method::Post, ORG, FOLDER, "/entries", ticket);
    let mut twice = at(ticket(ORG, NOW + 1, 7));
    twice.headers.push(twice.headers[0].clone());
    for req in [
        at(None),
        at(ticket(ORG, NOW + 1, 8)),
        at(ticket(FOLDER, NOW + 1, 7)),
        at(Some("x.y".into())),
        twice,
    ] {
        assert_eq!(checked(&req), Err(Refused::BadTicket));
    }
}

#[test]
fn an_ended_ticket_still_reads_the_team_log_opens_the_socket_and_posts_a_receipt() {
    let ended = |method, log, tail| checked(&request(method, ORG, log, tail, ticket(ORG, NOW, 7)));
    assert_eq!(
        ended(Method::Get, ORG, "/entries?after=0"),
        Ok(What::GetEntries)
    );
    assert_eq!(ended(Method::Get, ORG, "/socket"), Ok(What::Socket));
    assert_eq!(
        ended(Method::Post, FOLDER, "/removed"),
        Ok(What::PostRemoved)
    );
    for (method, log, tail) in [
        (Method::Post, ORG, "/entries"),
        (Method::Get, FOLDER, "/entries?after=0"),
        (Method::Get, ORG, "/access"),
        (Method::Post, ORG, "/b/get"),
        (Method::Get, ORG, "/removed"),
    ] {
        assert_eq!(
            ended(method, log, tail),
            Err(Refused::TicketExpired),
            "{tail}"
        );
    }
}

#[test]
fn what_one_object_tells_another_is_no_route_from_outside() {
    for path in [
        format!("/_/report/{}", ORG.hex()),
        format!("/_/cut/{}", ORG.hex()),
        format!("/_/admin/{}", ORG.hex()),
        "/_/record".to_string(),
    ] {
        let mut req = request(Method::Post, ORG, ORG, "", ticket(ORG, NOW + 1, 7));
        req.path = path;
        assert_eq!(checked(&req), Err(Refused::NotFound));
    }
}

#[test]
fn a_body_is_read_no_further_than_the_most_a_route_takes() {
    assert_eq!(body_cap(What::PostEntries), 2_097_152);
    assert_eq!(body_cap(What::PostBlobs), 2_097_152 + 4 + 4 * 500);
    assert_eq!(body_cap(What::GetBlobs), 4 + 32 * 500);
    assert_eq!(body_cap(What::PostJoin), 16_384 + 64);
    assert_eq!(body_cap(What::PostRefuse(1)), 16_384 + 64);
    assert_eq!(body_cap(What::PostRemoved), 8192 + 4);
    assert_eq!(body_cap(What::PostRecovery), 16_384 + 64);
    assert_eq!(body_cap(What::HoldJoin(1)), 16_384 + 64);
    for read in [
        What::GetEntries,
        What::Socket,
        What::GetAccess,
        What::GetRemoved,
        What::GetJoinList,
        What::GetJoin(1),
        What::GetRecovery,
    ] {
        assert_eq!(body_cap(read), 0, "{read:?}");
    }
}

#[test]
fn blobs_past_the_byte_limit_are_named_as_omitted() {
    let blobs: Vec<Vec<u8>> = vec![vec![1; 1_500_000], vec![2; 700_000], vec![3; 500_000]];
    let hashes: Vec<[u8; 32]> = blobs
        .iter()
        .map(|b| Blob::new(ORG, b.clone()).sha256())
        .collect();
    let found = vec![
        Some(blobs[0].clone()),
        Some(blobs[1].clone()),
        Some(blobs[2].clone()),
    ];
    let mut asked = hashes.clone();
    asked.extend([[9; 32], hashes[0]]);
    let held = [hashes[0], hashes[1], hashes[2]];
    let out = got(&asked, &held, found);
    assert_eq!(out.blobs, [blobs[0].clone(), blobs[2].clone()]);
    assert_eq!(out.omitted, [hashes[1], [9; 32]]);
}

#[test]
fn a_socket_is_pushed_only_the_heads_that_moved() {
    let head = |seq| Head {
        seq,
        hash: [seq as u8; 32],
    };
    let before = [(ORG, head(1)), (FOLDER, head(4))];
    let after = [(ORG, head(2)), (FOLDER, head(4)), (Id([9; 16]), head(1))];
    assert_eq!(
        changed(&before, &after),
        [(ORG, head(2)), (Id([9; 16]), head(1))]
    );
    assert!(changed(&before, &[]).is_empty());
}

#[test]
fn a_failed_delivery_is_retried_after_a_second_and_at_most_a_minute_apart() {
    assert_eq!(retry_after_ms(1), 1_000);
    assert_eq!(retry_after_ms(2), 2_000);
    assert_eq!(retry_after_ms(7), 60_000);
    assert_eq!(retry_after_ms(u32::MAX), 60_000);
}

#[test]
fn a_blob_key_gives_back_its_hash() {
    let blob = Blob::new(ORG, b"sealed".to_vec());
    assert_eq!(hash_of_key(&blob.key()), Some(blob.sha256()));
    assert_eq!(hash_of_key("o/x/b/short"), None);
    assert_eq!(hash_of_key(&format!("o/x/b/{}", "g".repeat(64))), None);
}

#[test]
fn one_network_shares_a_rate_limit_key() {
    assert_eq!(limit_key("2001:db8:1:2:3:4:5:6"), "2001:db8:1:2::/64");
    assert_eq!(limit_key("::ffff:192.0.2.1"), "192.0.2.1");
    assert_eq!(limit_key("192.0.2.1"), "192.0.2.1");
}

#[test]
fn an_object_names_its_organisation_and_log_once_made() {
    let log = crate::support::Log::new(FOLDER);
    let held = || log.atomically(|db| brain_relay::owner(db)).unwrap();
    assert_eq!(held(), None);
    log.make(1, &[]);
    assert_eq!(held(), Some((ORG, FOLDER)));
}

/// Runs `front` with the limits in `full` used up, and says which limits it asked, with what key.
fn fronted(req: &Request, full: &[&str]) -> (Result<What, Refused>, Vec<(&'static str, String)>) {
    let asked = RefCell::new(Vec::new());
    let key = key(7).verifying_key();
    let allow = async |limit: &'static str, address: String| {
        asked.borrow_mut().push((limit, address));
        Ok::<_, Infallible>(!full.contains(&limit))
    };
    let route = {
        let mut run = pin!(front(req, "2001:db8:1:2::9", &key, NOW, allow));
        let Poll::Ready(Ok(route)) = run.as_mut().poll(&mut Context::from_waker(Waker::noop()))
        else {
            panic!("front waits on nothing but the limits");
        };
        route
    };
    (route.map(|route| route.what), asked.into_inner())
}

#[test]
fn an_address_over_its_limit_is_refused_before_its_ticket_is_read() {
    let forged = request(
        Method::Post,
        ORG,
        FOLDER,
        "/entries",
        ticket(ORG, NOW + 1, 8),
    );
    assert_eq!(fronted(&forged, &["RELAY_LIMIT"]).0, Err(Refused::Rate));
    assert_eq!(fronted(&forged, &[]).0, Err(Refused::BadTicket));
}

#[test]
fn a_join_has_its_own_tighter_limit_by_address() {
    let join = request(Method::Post, ORG, ORG, "/join", ticket(ORG, NOW + 1, 7));
    let network = "2001:db8:1:2::/64".to_string();
    let (out, asked) = fronted(&join, &["JOIN_LIMIT"]);
    assert_eq!(out, Err(Refused::Rate));
    assert_eq!(
        asked,
        [
            ("RELAY_LIMIT", network.clone()),
            ("JOIN_LIMIT", network.clone())
        ]
    );
    assert_eq!(fronted(&join, &[]).0, Ok(What::PostJoin));
    // No other route counts against it.
    let read = request(
        Method::Get,
        ORG,
        ORG,
        "/entries?after=0",
        ticket(ORG, NOW + 1, 7),
    );
    assert_eq!(
        fronted(&read, &["JOIN_LIMIT"]),
        (Ok(What::GetEntries), vec![("RELAY_LIMIT", network)])
    );
}

#[test]
fn the_config_binds_the_join_limit_at_five_a_minute() {
    let config = include_str!("../../wrangler.toml");
    let binding = "name = \"JOIN_LIMIT\"\nnamespace_id = \"20003\"\n\n  [ratelimits.simple]\n  limit = 5\n  period = 60\n";
    assert!(config.contains(binding));
}

#[test]
fn new_debt_is_sent_at_once_and_old_debt_keeps_its_alarm() {
    // Nothing owed sets nothing.
    assert!(!send_now(None, None, false));
    assert!(!send_now(Some(3), None, false));
    // A message queued by this request goes now, also past a retry's delay.
    assert!(send_now(None, Some(1), false));
    assert!(send_now(Some(3), Some(4), true));
    // One queued before keeps its alarm, and gets one when a failure left it none.
    assert!(!send_now(Some(4), Some(4), true));
    assert!(send_now(Some(4), Some(4), false));
}
