//! Who is answered: a signed request by a listed key, once.

use brain_relay::What;
use brain_wire::{AccessState, Listed, Method, Right, SIGNATURE_HEADER, Wire};

use crate::support::{FOLDER, Log, NOW, body, listed, status};

fn ask(log: &Log, n: u8) -> u16 {
    status(&log.call(n, What::GetAccess, Method::Get, "/access", Vec::new()))
}

#[test]
fn an_admin_reads_the_access_list_as_it_stands() {
    let log = Log::new(FOLDER);
    let mut keys = vec![listed(1, Right::Admin), listed(2, Right::Read)];
    log.seed(&keys);
    let then = log.call(1, What::GetAccess, Method::Get, "/access", Vec::new());
    keys.sort_by_key(|listed| listed.key);
    let state = AccessState {
        version: 1,
        epoch: 1,
        keys,
    };
    assert_eq!(AccessState::from_bytes(&body(then)).unwrap(), state);
}

#[test]
fn an_unsigned_or_unlisted_request_reads_nothing() {
    let log = Log::new(FOLDER);
    log.seed(&[listed(1, Right::Admin), listed(2, Right::Write)]);
    for n in [2, 9] {
        assert_eq!(ask(&log, n), 403);
    }
    for what in [What::GetAccess, What::PostJoin, What::GetRecovery] {
        let mut req = log.request(1, Method::Get, "/access", Vec::new());
        req.headers.retain(|(name, _)| name != SIGNATURE_HEADER);
        assert_eq!(status(&log.serve(what, &req).unwrap()), 401);
    }
    assert_eq!(log.count("nonces"), 0);
}

#[test]
fn a_log_that_was_never_made_answers_no_one() {
    assert_eq!(ask(&Log::new(FOLDER), 1), 403);
}

#[test]
fn an_expired_key_is_refused_at_once() {
    let mut log = Log::new(FOLDER);
    log.seed(&[Listed {
        not_after: Some(NOW + 10),
        ..listed(1, Right::Admin)
    }]);
    assert_eq!(ask(&log, 1), 200);
    log.now = NOW + 10;
    assert_eq!(ask(&log, 1), 403);
}

#[test]
fn a_replayed_nonce_is_refused_and_old_ones_are_cleared() {
    let mut log = Log::new(FOLDER);
    log.seed(&[listed(1, Right::Admin)]);
    let req = log.request(1, Method::Get, "/access", Vec::new());
    assert_eq!(status(&log.serve(What::GetAccess, &req).unwrap()), 200);
    assert_eq!(status(&log.serve(What::GetAccess, &req).unwrap()), 401);
    assert_eq!(ask(&log, 1), 200);
    assert_eq!(log.count("nonces"), 2);
    // Kept for twice the freshness window, then cleared.
    log.now = NOW + 120_001;
    assert_eq!(ask(&log, 1), 200);
    assert_eq!(log.count("nonces"), 1);
}

#[test]
fn only_an_admin_is_asked_to_start_a_log() {
    let log = Log::new(FOLDER);
    let is_admin = |n: u8| {
        let key = crate::support::public(n);
        log.atomically(|db| brain_relay::is_admin(db, NOW, &key))
            .unwrap()
    };
    assert!(!is_admin(1));
    log.seed(&[listed(1, Right::Admin), listed(2, Right::Write)]);
    assert!(is_admin(1));
    assert!(!is_admin(2));
}
