use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use brain_log::{WorkspaceId, request};
use brain_sync::relay::{Limit, Relay, RelayError, State};

use crate::loopback::{Space, T0, Wall, key, pk};
use crate::support::{Raw, read_http, write_http};

/// A server that gives one answer to everything and keeps what it was asked.
fn canned(status: u16, body: &[u8]) -> (String, Arc<Mutex<Vec<Raw>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let (log, body) = (asked.clone(), body.to_vec());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            log.lock().unwrap().push(read_http(&mut stream));
            write_http(&mut stream, status, &body);
        }
    });
    (url, asked)
}

fn client(url: &str) -> Relay {
    Relay::new(
        url,
        WorkspaceId([7; 16]),
        "a-ticket".into(),
        key(1),
        Wall::new(),
    )
}

#[test]
fn each_answer_maps_to_its_state() {
    use RelayError as E;
    use State as S;
    let table: Vec<(u16, &[u8], E, Option<S>)> = vec![
        (401, b"stale-request", E::StaleRequest, Some(S::ClockWrong)),
        (422, b"clock-ahead", E::ClockAhead, Some(S::ClockWrong)),
        (401, b"removed", E::Removed, Some(S::Removed)),
        (401, b"ticket-expired", E::TicketExpired, None),
        (403, b"revoked", E::Revoked, Some(S::SignedOut)),
        (
            413,
            b"over-limit\nbytes",
            E::Full(Limit::Bytes),
            Some(S::Full(Limit::Bytes)),
        ),
        (
            413,
            b"over-limit\ncomputers",
            E::Full(Limit::Computers),
            Some(S::Full(Limit::Computers)),
        ),
        (
            413,
            b"over-limit\nrequest",
            E::Full(Limit::Request),
            Some(S::Full(Limit::Request)),
        ),
        (
            409,
            b"author-head\nentry-bytes",
            E::AuthorHead(b"entry-bytes".to_vec()),
            None,
        ),
        (409, b"membership-head", E::MembershipHead, None),
        (410, b"deleted", E::Deleted, Some(S::Deleted)),
        (412, b"stale-epoch", E::StaleEpoch, None),
        (
            404,
            b"unknown-workspace",
            E::Refused {
                status: 404,
                code: "unknown-workspace".into(),
            },
            Some(S::Offline),
        ),
        (
            502,
            b"<html>bad gateway</html>",
            E::Offline,
            Some(S::Offline),
        ),
        (500, b"", E::Offline, Some(S::Offline)),
        // a limit the relay did not name is no limit this client knows
        (
            413,
            b"over-limit\nsomething",
            E::Refused {
                status: 413,
                code: "over-limit".into(),
            },
            Some(S::Offline),
        ),
    ];
    for (status, body, error, state) in table {
        let (url, _) = canned(status, body);
        let got = client(&url).joins().unwrap_err();
        assert_eq!(got, error, "{status} {}", String::from_utf8_lossy(body));
        assert_eq!(
            got.state(),
            state,
            "{status} {}",
            String::from_utf8_lossy(body)
        );
    }
}

#[test]
fn an_answer_that_is_not_the_contract_is_offline_not_success() {
    for body in [&b"<html>"[..], b"{}", br#"{"joins": "no"}"#] {
        let (url, _) = canned(200, body);
        assert_eq!(client(&url).joins().unwrap_err(), RelayError::Offline);
    }
    let (url, _) = canned(200, b"{}");
    assert_eq!(client(&url).entries(0).unwrap_err(), RelayError::Offline);
    // nobody listening
    let gone = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}", l.local_addr().unwrap())
    };
    assert_eq!(client(&gone).joins().unwrap_err(), RelayError::Offline);
}

#[test]
fn a_request_is_signed_by_the_computer_and_carries_the_ticket() {
    let (url, asked) = canned(200, br#"{"joins": []}"#);
    let relay = client(&url);
    relay.joins().unwrap();
    let asked = asked.lock().unwrap();
    let r = &asked[0];
    assert_eq!(r.header("brain-ticket"), "a-ticket");
    assert_eq!(r.method, "GET");
    assert_eq!(r.path, format!("/v1/w/{}/join", "07".repeat(16)));
    let signer = request::verify(&r.header("brain-auth"), &r.method, &r.path, &r.body, T0).unwrap();
    assert_eq!(signer, pk(&key(1)));
    assert_eq!(signer, relay.computer());
    // a signature for this path is no signature for another
    assert!(request::verify(&r.header("brain-auth"), "GET", "/v1/w/x/join", &r.body, T0).is_err());
}

#[test]
fn a_clock_ten_minutes_behind_is_said() {
    let space = Space::start();
    let a = space.found(key(1), &key(100));
    let behind = Wall::new();
    space.wall.advance_secs(600);
    let relay = space.relay_on(a.ws, &key(1), behind);
    let e = relay.entries(0).unwrap_err();
    assert_eq!(e, RelayError::StaleRequest);
    assert_eq!(e.state(), Some(State::ClockWrong));
    assert!(space.relay(a.ws, &key(1)).entries(0).is_ok());
}

#[test]
fn a_ticket_that_has_run_out_is_said_so_it_can_be_renewed() {
    let space = Space::start();
    let a = space.found(key(1), &key(100));
    let mut relay = space.relay(a.ws, &key(1));
    relay.set_ticket(space.ticket_for(a.ws, &key(1), T0 / 1000 - 10));
    let e = relay.entries(0).unwrap_err();
    assert_eq!(e, RelayError::TicketExpired);
    assert_eq!(e.state(), None);
    relay.set_ticket(space.ticket_for(a.ws, &key(1), T0 / 1000 + 600));
    assert!(relay.entries(0).is_ok());
}

#[test]
fn entries_come_back_numbered_and_a_resend_is_taken_once() {
    let space = Space::start();
    let mut a = space.found(key(1), &key(100));
    let note = a.note(&space, vec![5; 40]).unwrap();
    let relay = a.relay(&space);
    // the same bytes again: accepted, and still one entry
    relay.post_entries(std::slice::from_ref(&note)).unwrap();
    let page = relay.entries(0).unwrap();
    assert!(!page.more);
    assert_eq!(page.release, None);
    let got: Vec<(u64, u16)> = page
        .entries
        .iter()
        .map(|r| (r.receipt, r.entry.kind))
        .collect();
    assert_eq!(got, vec![(1, brain_log::MEMBERSHIP), (2, brain_log::NOTE)]);
    assert_eq!(page.entries[1].entry, note);
    assert!(relay.entries(2).unwrap().entries.is_empty());
}

#[test]
fn a_removed_computer_is_told_it_was_removed() {
    let space = Space::start();
    let mut a = space.found(key(1), &key(100));
    a.add(&space, pk(&key(3))).unwrap();
    let c = space.relay(a.ws, &key(3));
    assert!(c.entries(0).is_ok());
    a.remove(&space, pk(&key(3)), 0).unwrap();
    let e = c.entries(0).unwrap_err();
    assert_eq!(e, RelayError::Removed);
    assert_eq!(e.state(), Some(State::Removed));
}

#[test]
fn a_stale_removal_returns_the_head_it_should_have_named() {
    let space = Space::start();
    let mut a = space.found(key(1), &key(100));
    a.add(&space, pk(&key(3))).unwrap();
    // c wrote one entry that the removal does not name
    let mut c = a.as_author(key(3));
    let held = c.note(&space, vec![1; 8]).unwrap();
    let e = a.remove(&space, pk(&key(3)), 0).unwrap_err();
    assert_eq!(e, RelayError::AuthorHead(held.to_bytes()));
    assert_eq!(e.state(), None);
}
